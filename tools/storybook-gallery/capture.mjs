#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { PNG } from "pngjs";
import {
  ensureDir,
  launchResolvedChromium,
  parseCliArgs,
  parseViewports,
  safeStoryId,
  startStaticServer,
} from "./lib.mjs";

function usage() {
  console.log(`Usage: capture.mjs [OPTIONS]

Options:
  --storybook-dir <dir>      必須: Storybook の静的出力ディレクトリ（index.json / iframe.html を含む）
  --out-dir <dir>            必須: スクショと manifest.json の出力先
  --viewports <spec>         必須: name:WxH または name:label:WxH のカンマ区切り
  --concurrency <n>          並列数（既定: 4）
  --executable-path <path>   使用する Chromium 実行ファイルのパス
  --locale <locale>          ロケール（既定: ja-JP）
  --timezone <tz>            タイムゾーン（既定: Asia/Tokyo）
  --filter <regex>           ストーリー絞り込み正規表現（id / title / name）
  -h, --help                 ヘルプを表示`);
}

function readStorybookEntries(storybookDir, filterRegex) {
  const indexPath = path.join(storybookDir, "index.json");
  const iframePath = path.join(storybookDir, "iframe.html");
  if (!fs.existsSync(indexPath) || !fs.statSync(indexPath).isFile()) {
    throw new Error(`Storybook の index.json が見つからない: ${indexPath}`);
  }
  if (!fs.existsSync(iframePath) || !fs.statSync(iframePath).isFile()) {
    throw new Error(`Storybook の iframe.html が見つからない: ${iframePath}`);
  }
  let indexData;
  try {
    indexData = JSON.parse(fs.readFileSync(indexPath, "utf8"));
  } catch (err) {
    throw new Error(`index.json の解析に失敗した: ${err instanceof Error ? err.message : String(err)}`);
  }
  const rawEntries = Object.values(indexData.entries || {});
  const stories = rawEntries
    .filter((e) => e && e.type === "story")
    .filter((e) => {
      if (!filterRegex) return true;
      return (
        filterRegex.test(e.id) ||
        filterRegex.test(e.title || "") ||
        filterRegex.test(e.name || "")
      );
    })
    .map((e) => ({
      id: e.id,
      safeId: safeStoryId(e.id),
      title: e.title || "",
      name: e.name || "",
      tags: Array.isArray(e.tags) ? e.tags : [],
    }));

  if (stories.length === 0) {
    throw new Error(
      filterRegex
        ? `フィルタ ${filterRegex} に一致するストーリーが 0 件である`
        : "index.json に type === 'story' のストーリーが 1 件も無い",
    );
  }
  return stories;
}

async function waitForStoryStable(page) {
  // Storybook の描画完了・エラー表示・フォント読込を待つ
  await page.waitForFunction(() => {
    const b = document.body;
    if (!b) return false;
    if (b.classList.contains("sb-show-errordisplay") || b.classList.contains("sb-show-nopreview")) {
      return true;
    }
    const root = document.getElementById("storybook-root");
    return (
      b.classList.contains("sb-show-main") &&
      !b.classList.contains("sb-show-preparing-story") &&
      Boolean(root) &&
      root.childElementCount > 0
    );
  }, { timeout: 30000 });

  const renderIssue = await page.evaluate(() => {
    const b = document.body;
    if (b.classList.contains("sb-show-errordisplay")) {
      const msg = document.querySelector("#error-message, .sb-errordisplay")?.textContent?.trim();
      return `Storybook error display: ${msg || "unknown error"}`;
    }
    if (b.classList.contains("sb-show-nopreview")) {
      return "Storybook nopreview: story failed to render";
    }
    return null;
  });
  if (renderIssue) {
    throw new Error(renderIssue);
  }

  // play 関数・非同期 fetch・DOM 安定 + フォント + 2 フレームを待つ
  await page.evaluate(async () => {
    if (document.fonts?.ready) {
      await document.fonts.ready;
    }
    await new Promise((resolve) => {
      let quietTimer = null;
      const maxTimer = window.setTimeout(() => {
        observer.disconnect();
        if (quietTimer !== null) clearTimeout(quietTimer);
        resolve();
      }, 1500);
      const resetQuiet = () => {
        if (quietTimer !== null) clearTimeout(quietTimer);
        quietTimer = window.setTimeout(() => {
          clearTimeout(maxTimer);
          observer.disconnect();
          resolve();
        }, 160);
      };
      const observer = new MutationObserver(resetQuiet);
      observer.observe(document.body, {
        childList: true,
        subtree: true,
        attributes: true,
        characterData: true,
      });
      resetQuiet();
    });
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  });
}

async function captureSingleTask(browser, baseUrl, port, outDir, locale, timezone, task) {
  const { story, viewport } = task;
  const failures = [];
  const context = await browser.newContext({
    viewport: { width: viewport.width, height: viewport.height },
    locale,
    timezoneId: timezone,
    reducedMotion: "reduce",
    deviceScaleFactor: 1,
  });

  await context.addInitScript(() => {
    const OrigWebSocket = window.WebSocket;
    window.__CAPTURED_WS_ATTEMPTS__ = [];
    window.WebSocket = function GuardedWebSocket(url, protocols) {
      window.__CAPTURED_WS_ATTEMPTS__.push(String(url));
      if (typeof OrigWebSocket === "function") {
        throw new Error(`WebSocket connection is forbidden in Storybook: ${String(url)}`);
      }
      throw new Error(`WebSocket connection is forbidden in Storybook: ${String(url)}`);
    };
    window.WebSocket.CONNECTING = 0;
    window.WebSocket.OPEN = 1;
    window.WebSocket.CLOSING = 2;
    window.WebSocket.CLOSED = 3;
  });

  const page = await context.newPage();

  page.on("pageerror", (err) => {
    failures.push({
      type: "pageerror",
      detail: err instanceof Error ? err.stack || err.message : String(err),
    });
  });

  page.on("console", (msg) => {
    if (msg.type() === "error") {
      const loc = msg.location()?.url;
      failures.push({
        type: "console.error",
        detail: loc ? `${msg.text()} (${loc})` : msg.text(),
      });
    }
  });

  page.on("websocket", (ws) => {
    failures.push({
      type: "websocket",
      detail: ws.url(),
    });
  });

  page.on("requestfailed", (req) => {
    failures.push({
      type: "requestfailed",
      detail: `${req.method()} ${req.url()} (${req.failure()?.errorText || "unknown"})`,
    });
  });

  const localOrigin = `http://127.0.0.1:${port}`;
  page.on("request", (req) => {
    const url = req.url();
    if (url.startsWith("data:") || url.startsWith("blob:")) return;
    if (!url.startsWith(`${localOrigin}/`) && url !== localOrigin) {
      failures.push({
        type: "external-request",
        detail: `${req.method()} ${url}`,
      });
    }
  });

  page.on("response", (res) => {
    const status = res.status();
    if (status === 404 || status >= 500) {
      failures.push({
        type: `http-${status}`,
        detail: `${res.request().method()} ${res.url()}`,
      });
    }
  });

  try {
    const storyUrl = `${baseUrl}/iframe.html?id=${encodeURIComponent(story.id)}&viewMode=story`;
    await page.goto(storyUrl, { waitUntil: "domcontentloaded", timeout: 30000 });
    await waitForStoryStable(page);

    const wsAttempts = await page.evaluate(() => window.__CAPTURED_WS_ATTEMPTS__ || []);
    for (const wsUrl of wsAttempts) {
      failures.push({ type: "websocket-init", detail: wsUrl });
    }

    if (failures.length > 0) {
      return { story, viewport, failures };
    }

    const relImagePath = path.posix.join("images", viewport.name, `${story.safeId}.png`);
    const absImagePath = path.join(outDir, relImagePath);
    ensureDir(path.dirname(absImagePath));

    await page.screenshot({
      path: absImagePath,
      fullPage: true,
      animations: "disabled",
    });

    const png = PNG.sync.read(fs.readFileSync(absImagePath));
    return {
      story,
      viewport,
      failures,
      shot: {
        path: relImagePath,
        width: png.width,
        height: png.height,
      },
    };
  } catch (err) {
    failures.push({
      type: "capture-exception",
      detail: err instanceof Error ? err.stack || err.message : String(err),
    });
    return { story, viewport, failures };
  } finally {
    await context.close();
  }
}

export async function captureStorybook({
  storybookDir,
  outDir,
  viewports,
  concurrency = 4,
  executablePath,
  locale = "ja-JP",
  timezone = "Asia/Tokyo",
  filterRegex = null,
  targetPairs = null,
}) {
  const stories = readStorybookEntries(storybookDir, filterRegex);
  const tasks = [];
  for (const story of stories) {
    for (const viewport of viewports) {
      if (targetPairs && !targetPairs.has(`${story.id}\0${viewport.name}`)) {
        continue;
      }
      tasks.push({ story, viewport });
    }
  }

  if (tasks.length === 0) {
    throw new Error("撮影対象タスクが 0 件である");
  }

  ensureDir(outDir);
  const server = await startStaticServer(storybookDir);
  const { browser, executablePath: resolvedExePath } = await launchResolvedChromium(executablePath);
  const browserVersion = browser.version();

  const results = new Array(tasks.length);
  let cursor = 0;

  try {
    const workerCount = Math.min(Math.max(1, concurrency), tasks.length);
    await Promise.all(
      Array.from({ length: workerCount }, async () => {
        while (true) {
          const idx = cursor;
          cursor += 1;
          if (idx >= tasks.length) break;
          results[idx] = await captureSingleTask(
            browser,
            server.baseUrl,
            server.port,
            outDir,
            locale,
            timezone,
            tasks[idx],
          );
        }
      }),
    );
  } finally {
    await browser.close();
    await server.close();
  }

  const allFailures = results.filter((r) => r.failures.length > 0);
  if (allFailures.length > 0) {
    for (const item of allFailures) {
      for (const f of item.failures) {
        console.error(
          `[capture error] story=${item.story.id} viewport=${item.viewport.name} type=${f.type} detail=${f.detail}`,
        );
      }
    }
    throw new Error(`撮影中に ${allFailures.length} 件のエラーを検知した`);
  }

  const storyMap = new Map();
  for (const r of results) {
    let entry = storyMap.get(r.story.id);
    if (!entry) {
      entry = {
        id: r.story.id,
        safeId: r.story.safeId,
        title: r.story.title,
        name: r.story.name,
        screenshots: {},
      };
      storyMap.set(r.story.id, entry);
    }
    entry.screenshots[r.viewport.name] = r.shot;
  }

  const manifest = {
    version: 1,
    capturedAt: new Date().toISOString(),
    locale,
    timezone,
    browser: {
      executablePath: resolvedExePath,
      version: browserVersion,
    },
    viewports,
    stories: [...storyMap.values()],
  };

  fs.writeFileSync(path.join(outDir, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  return manifest;
}

async function main() {
  const { values, bools } = parseCliArgs(process.argv.slice(2), {
    valueFlags: [
      "storybook-dir",
      "out-dir",
      "viewports",
      "concurrency",
      "executable-path",
      "locale",
      "timezone",
      "filter",
    ],
  });

  if (bools.has("help")) {
    usage();
    return;
  }

  const storybookDir = values.get("storybook-dir");
  const outDir = values.get("out-dir");
  const viewportsSpec = values.get("viewports");
  if (!storybookDir || !outDir) {
    throw new Error("--storybook-dir と --out-dir は必須である");
  }

  const viewports = parseViewports(viewportsSpec);
  const concurrencyRaw = values.get("concurrency") ?? "4";
  const concurrency = Number(concurrencyRaw);
  if (!Number.isInteger(concurrency) || concurrency <= 0) {
    throw new Error(`--concurrency は正の整数である必要がある: ${concurrencyRaw}`);
  }
  const filterRaw = values.get("filter");
  const filterRegex = filterRaw ? new RegExp(filterRaw) : null;

  const manifest = await captureStorybook({
    storybookDir,
    outDir,
    viewports,
    concurrency,
    executablePath: values.get("executable-path"),
    locale: values.get("locale") ?? "ja-JP",
    timezone: values.get("timezone") ?? "Asia/Tokyo",
    filterRegex,
  });

  console.log(
    `撮影完了: ${manifest.stories.length} ストーリー × ${manifest.viewports.length} 画面幅 (browser: ${manifest.browser.version})`,
  );
}

if (import.meta.url === `file://${process.argv[1]}` || fs.realpathSync(process.argv[1]) === fs.realpathSync(new URL(import.meta.url).pathname)) {
  main().catch((err) => {
    console.error(`❌ ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  });
}
