import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { PNG } from "pngjs";
import { chromium } from "playwright";
import { compareCaptures } from "../compare.mjs";
import { parseViewports, resolveChromiumExecutable, safeStoryId, startStaticServer } from "../lib.mjs";

const TOOL_DIR = path.resolve(new URL("..", import.meta.url).pathname);

function makeSolidPng(width, height, rgba, mutatePixels = []) {
  const png = new PNG({ width, height });
  for (let i = 0; i < width * height; i += 1) {
    const off = i * 4;
    png.data[off] = rgba[0];
    png.data[off + 1] = rgba[1];
    png.data[off + 2] = rgba[2];
    png.data[off + 3] = rgba[3];
  }
  for (const [x, y, color] of mutatePixels) {
    const off = (y * width + x) * 4;
    png.data[off] = color[0];
    png.data[off + 1] = color[1];
    png.data[off + 2] = color[2];
    png.data[off + 3] = color[3];
  }
  return PNG.sync.write(png);
}

function writeCaptureDir(dir, browserVersion, stories) {
  fs.mkdirSync(dir, { recursive: true });
  const manifestStories = [];
  for (const s of stories) {
    const safeId = safeStoryId(s.id);
    const screenshots = {};
    for (const [vp, spec] of Object.entries(s.shots)) {
      const rel = path.posix.join("images", vp, `${safeId}.png`);
      const abs = path.join(dir, rel);
      fs.mkdirSync(path.dirname(abs), { recursive: true });
      fs.writeFileSync(abs, spec.buf);
      screenshots[vp] = { path: rel, width: spec.width, height: spec.height };
    }
    manifestStories.push({
      id: s.id,
      safeId,
      title: s.title || "Test",
      name: s.name || s.id,
      screenshots,
    });
  }
  const manifest = {
    version: 1,
    capturedAt: "2026-12-16T00:00:00.000Z",
    locale: "ja-JP",
    timezone: "Asia/Tokyo",
    browser: { executablePath: "/usr/bin/chromium", version: browserVersion },
    viewports: [{ name: "desktop", label: "PC", width: 1280, height: 800 }],
    stories: manifestStories,
  };
  fs.writeFileSync(path.join(dir, "manifest.json"), JSON.stringify(manifest, null, 2));
}

function runTool(script, args) {
  return spawnSync(process.execPath, [path.join(TOOL_DIR, script), ...args], {
    encoding: "utf8",
  });
}

test("parseViewports parses 2-part and 3-part specs and rejects invalid input", () => {
  const parsed = parseViewports("mobile:スマホ:390x844,desktop:1280x800");
  assert.deepEqual(parsed, [
    { name: "mobile", label: "スマホ", width: 390, height: 844 },
    { name: "desktop", label: "desktop", width: 1280, height: 800 },
  ]);
  assert.throws(() => parseViewports(""));
  assert.throws(() => parseViewports("mobile:390x844,mobile:400x800"));
  assert.throws(() => parseViewports("bad:0x100"));
});

test("resolveChromiumExecutable prioritizes explicit args and refuses implicit fallback", () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sb-exe-"));
  const fake1 = path.join(tmpDir, "chrome1");
  const fake2 = path.join(tmpDir, "chrome2");
  fs.writeFileSync(fake1, "");
  fs.writeFileSync(fake2, "");

  const prevPw = process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;
  const prevCh = process.env.CHROMIUM_PATH;
  try {
    process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH = fake2;
    process.env.CHROMIUM_PATH = fake2;
    assert.equal(resolveChromiumExecutable(fake1).executablePath, fake1);
    assert.equal(resolveChromiumExecutable(undefined).executablePath, fake2);

    assert.throws(() => resolveChromiumExecutable(path.join(tmpDir, "missing")));
    assert.throws(() => resolveChromiumExecutable(tmpDir));

    delete process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;
    process.env.CHROMIUM_PATH = path.join(tmpDir, "missing-env");
    assert.throws(() => resolveChromiumExecutable(undefined));
  } finally {
    if (prevPw === undefined) delete process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;
    else process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH = prevPw;
    if (prevCh === undefined) delete process.env.CHROMIUM_PATH;
    else process.env.CHROMIUM_PATH = prevCh;
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test("compare.mjs and build-gallery.mjs reject missing or conflicting CLI flags", () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sb-cli-"));
  try {
    const headDir = path.join(tmpDir, "head");
    writeCaptureDir(headDir, "158.0", [
      { id: "s1", shots: { desktop: { buf: makeSolidPng(10, 10, [0, 0, 0, 255]), width: 10, height: 10 } } },
    ]);

    // --base-dir と --empty-base の同時指定・両方省略は失敗
    assert.notEqual(
      runTool("compare.mjs", ["--head-dir", headDir, "--base-dir", headDir, "--empty-base", "--out-dir", path.join(tmpDir, "o1")]).status,
      0,
    );
    assert.notEqual(
      runTool("compare.mjs", ["--head-dir", headDir, "--out-dir", path.join(tmpDir, "o2")]).status,
      0,
    );
    // 存在しない --base-dir や壊れた manifest.json は空ベースにせず失敗
    assert.notEqual(
      runTool("compare.mjs", ["--head-dir", headDir, "--base-dir", path.join(tmpDir, "missing"), "--out-dir", path.join(tmpDir, "o3")]).status,
      0,
    );
    const badBase = path.join(tmpDir, "bad-base");
    fs.mkdirSync(badBase);
    fs.writeFileSync(path.join(badBase, "manifest.json"), "{invalid");
    assert.notEqual(
      runTool("compare.mjs", ["--head-dir", headDir, "--base-dir", badBase, "--out-dir", path.join(tmpDir, "o4")]).status,
      0,
    );
    // 片方のみの --*-storybook-dir は失敗
    assert.notEqual(
      runTool("compare.mjs", ["--head-dir", headDir, "--base-dir", headDir, "--head-storybook-dir", tmpDir, "--out-dir", path.join(tmpDir, "o5")]).status,
      0,
    );
    // build-gallery.mjs でのモード混在・--base-dir 欠損は失敗
    assert.notEqual(
      runTool("build-gallery.mjs", ["--capture-dir", headDir, "--empty-base", "--out-dir", path.join(tmpDir, "g1")]).status,
      0,
    );
    assert.notEqual(
      runTool("build-gallery.mjs", ["--head-dir", headDir, "--base-dir", path.join(tmpDir, "missing"), "--out-dir", path.join(tmpDir, "g2")]).status,
      0,
    );
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

test("compareCaptures enforces AND threshold, sizeChanged, browserMismatch, and asset optimization", async () => {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sb-cmp-"));
  try {
    const baseDir = path.join(tmpDir, "base");
    const headDir = path.join(tmpDir, "head");
    const cmpDir = path.join(tmpDir, "cmp");
    const galDir = path.join(tmpDir, "gal");

    const tallMut20 = Array.from({ length: 20 }, (_, i) => [i, 0, [255, 0, 0, 255]]);
    const tallMut21 = Array.from({ length: 21 }, (_, i) => [i, 0, [255, 0, 0, 255]]);
    const smallMut5 = Array.from({ length: 5 }, (_, i) => [i, 0, [255, 0, 0, 255]]);

    writeCaptureDir(baseDir, "158.0.0.1", [
      // 1. 縦長 (100x10000) で 20px 変化 -> maxDiffPixels=20 かつ ratio=0.00002 <= 0.0001 -> unchanged
      { id: "tall-ok", shots: { desktop: { buf: makeSolidPng(100, 10000, [10, 20, 30, 255]), width: 100, height: 10000 } } },
      // 2. 縦長 (100x10000) で 21px 変化 -> ratio <= 0.0001 でも diffPixels > 20 なので changed
      { id: "tall-over-pixels", shots: { desktop: { buf: makeSolidPng(100, 10000, [10, 20, 30, 255]), width: 100, height: 10000 } } },
      // 3. 小画像 (100x100) で 5px 変化 -> diffPixels <= 20 でも ratio=0.0005 > 0.0001 なので changed
      { id: "small-over-ratio", shots: { desktop: { buf: makeSolidPng(100, 100, [10, 20, 30, 255]), width: 100, height: 100 } } },
      // 4. サイズ変化（重なる部分は同一でも sizeChanged=true -> changed）
      { id: "size-changed", shots: { desktop: { buf: makeSolidPng(50, 50, [10, 20, 30, 255]), width: 50, height: 50 } } },
      // 5. removed
      { id: "removed-story", shots: { desktop: { buf: makeSolidPng(20, 20, [10, 20, 30, 255]), width: 20, height: 20 } } },
    ]);

    writeCaptureDir(headDir, "159.0.0.0", [
      { id: "tall-ok", shots: { desktop: { buf: makeSolidPng(100, 10000, [10, 20, 30, 255], tallMut20), width: 100, height: 10000 } } },
      { id: "tall-over-pixels", shots: { desktop: { buf: makeSolidPng(100, 10000, [10, 20, 30, 255], tallMut21), width: 100, height: 10000 } } },
      { id: "small-over-ratio", shots: { desktop: { buf: makeSolidPng(100, 100, [10, 20, 30, 255], smallMut5), width: 100, height: 100 } } },
      { id: "size-changed", shots: { desktop: { buf: makeSolidPng(50, 60, [10, 20, 30, 255]), width: 50, height: 60 } } },
      { id: "added-story", shots: { desktop: { buf: makeSolidPng(20, 20, [10, 20, 30, 255]), width: 20, height: 20 } } },
    ]);

    const cmp = await compareCaptures({
      headDir,
      baseDir,
      outDir: cmpDir,
    });

    assert.equal(cmp.flakeCheck, false);
    assert.deepEqual(cmp.browserMismatch, { base: "158.0.0.1", head: "159.0.0.0" });
    assert.deepEqual(cmp.counts, { changed: 3, added: 1, removed: 1, flaky: 0, unchanged: 1 });

    const byId = new Map(cmp.entries.map((e) => [e.storyId, e]));
    assert.equal(byId.get("tall-ok").status, "unchanged");
    assert.equal(byId.get("tall-over-pixels").status, "changed");
    assert.equal(byId.get("small-over-ratio").status, "changed");
    assert.equal(byId.get("size-changed").status, "changed");
    assert.equal(byId.get("size-changed").sizeChanged, true);

    const buildRes = runTool("build-gallery.mjs", [
      "--compare-dir", cmpDir,
      "--head-dir", headDir,
      "--base-dir", baseDir,
      "--out-dir", galDir,
    ]);
    assert.equal(buildRes.status, 0, buildRes.stderr);

    // unchanged は head のみコピーし、base / diff を持たない
    const tallOkSafe = safeStoryId("tall-ok");
    assert.equal(fs.existsSync(path.join(galDir, "assets/head/desktop", `${tallOkSafe}.png`)), true);
    assert.equal(fs.existsSync(path.join(galDir, "assets/base/desktop", `${tallOkSafe}.png`)), false);
    assert.equal(fs.existsSync(path.join(galDir, "assets/diff/desktop", `${tallOkSafe}.png`)), false);

    // changed は base / head / diff すべてを持つ
    const tallOverSafe = safeStoryId("tall-over-pixels");
    assert.equal(fs.existsSync(path.join(galDir, "assets/head/desktop", `${tallOverSafe}.png`)), true);
    assert.equal(fs.existsSync(path.join(galDir, "assets/base/desktop", `${tallOverSafe}.png`)), true);
    assert.equal(fs.existsSync(path.join(galDir, "assets/diff/desktop", `${tallOverSafe}.png`)), true);
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
});

function hasUsableChromium() {
  try {
    resolveChromiumExecutable(undefined);
    return true;
  } catch {
    return false;
  }
}

function writeMockStorybook(dir, { variant = "base", flakyColor = "#1188ff", includeErrorStory = null } = {}) {
  fs.mkdirSync(dir, { recursive: true });
  const entries = {
    "demo--docs": { type: "docs", id: "demo--docs", title: "Demo", name: "Docs" },
    "demo--slow-play": { type: "story", id: "demo--slow-play", title: "Demo", name: "SlowPlay" },
    "demo--flaky": { type: "story", id: "demo--flaky", title: "Demo", name: "Flaky" },
    "demo--stable": { type: "story", id: "demo--stable", title: "Demo", name: "Stable" },
  };
  if (includeErrorStory) {
    entries[`demo--${includeErrorStory}`] = {
      type: "story",
      id: `demo--${includeErrorStory}`,
      title: "Demo",
      name: includeErrorStory,
    };
  }
  fs.writeFileSync(path.join(dir, "index.json"), JSON.stringify({ v: 5, entries }));

  const html = `<!doctype html>
<html>
<head><meta charset="utf-8" /><link rel="icon" href="data:," /></head>
<body class="sb-show-preparing-story">
  <div id="storybook-root"></div>
  <script>
    (function() {
      const ch = { emit() {} };
      window.__STORYBOOK_ADDONS_CHANNEL__ = ch;
      window.__STORYBOOK_PREVIEW__ = { currentRender: { phase: "rendering" } };
      const params = new URLSearchParams(location.search);
      const id = params.get("id");
      const root = document.getElementById("storybook-root");

      // Storybook 本番と同様に、play 完了前から sb-show-main を付与する
      document.body.classList.remove("sb-show-preparing-story");
      document.body.classList.add("sb-show-main");

      if (id === "demo--slow-play") {
        root.innerHTML = '<div style="width:120px;height:60px;background:#222;color:#fff">INITIAL</div>';
        setTimeout(() => {
          root.innerHTML = '<div style="width:120px;height:60px;background:${variant === "head" ? "#0a6" : "#246"};color:#fff">PLAY_DONE_${variant}</div>';
          window.__STORYBOOK_PREVIEW__.currentRender.phase = "finished";
          ch.emit("storyFinished", { storyId: id, status: "success" });
        }, 450);
      } else if (id === "demo--flaky") {
        root.innerHTML = '<div style="width:120px;height:60px;background:${flakyColor}">FLAKY</div>';
        window.__STORYBOOK_PREVIEW__.currentRender.phase = "finished";
        ch.emit("storyFinished", { storyId: id, status: "success" });
      } else if (id === "demo--stable") {
        // play が終わっても、入れ子の要素のスクロールは DOM を変えずに続く。
        root.style.cssText = "width:120px;height:60px;overflow:auto";
        root.innerHTML = '<div style="height:1600px"></div><div style="height:60px;background:#333;color:#fff">STABLE</div>';
        // フォントの読み込み完了時に上の段が伸び、移動先が変わる状況を再現する。
        Object.defineProperty(document.fonts, "ready", {
          value: new Promise((resolve) => requestAnimationFrame(() => {
            root.firstElementChild.style.height = "1700px";
            resolve(document.fonts);
          })),
        });
        root.lastElementChild.scrollIntoView({ behavior: "smooth", block: "end" });
        window.__STORYBOOK_PREVIEW__.currentRender.phase = "finished";
        ch.emit("storyFinished", { storyId: id, status: "success" });
      } else if (id === "demo--play-error") {
        root.innerHTML = '<div>PLAY_RUNNING</div>';
        setTimeout(() => {
          ch.emit("playFunctionThrewException", { message: "play assertion failed" });
          window.__STORYBOOK_PREVIEW__.currentRender.phase = "errored";
          ch.emit("storyFinished", { storyId: id, status: "error" });
        }, 250);
      } else if (id === "demo--console-error") {
        root.innerHTML = '<div>CONSOLE_ERR</div>';
        console.error("simulated console error");
        window.__STORYBOOK_PREVIEW__.currentRender.phase = "finished";
        ch.emit("storyFinished", { storyId: id, status: "success" });
      } else if (id === "demo--ws-attempt") {
        root.innerHTML = '<div>WS</div>';
        try { new WebSocket("ws://127.0.0.1:8787/ws"); } catch {}
        window.__STORYBOOK_PREVIEW__.currentRender.phase = "finished";
        ch.emit("storyFinished", { storyId: id, status: "success" });
      }
    })();
  </script>
</body>
</html>`;
  fs.writeFileSync(path.join(dir, "iframe.html"), html);
}

test(
  "Chromium e2e: waits for play completion, detects errors, and classifies flaky vs changed",
  { skip: process.platform === "darwin" && !hasUsableChromium() },
  async () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "sb-e2e-"));
    try {
      const baseSb = path.join(tmpDir, "sb-base");
      const headSb = path.join(tmpDir, "sb-head");
      const capBase = path.join(tmpDir, "cap-base");
      const capHead = path.join(tmpDir, "cap-head");
      const cmpOut = path.join(tmpDir, "cmp");

      writeMockStorybook(baseSb, { variant: "base", flakyColor: "#1188ff" });
      writeMockStorybook(headSb, { variant: "head", flakyColor: "#ff2200" });

      const r1 = runTool("capture.mjs", [
        "--storybook-dir", baseSb,
        "--out-dir", capBase,
        "--viewports", "desktop:160x100",
      ]);
      assert.equal(r1.status, 0, r1.stderr);
      const baseManifest = JSON.parse(fs.readFileSync(path.join(capBase, "manifest.json"), "utf8"));
      // docs エントリが除外されていること
      assert.equal(baseManifest.stories.some((s) => s.id === "demo--docs"), false);
      assert.equal(baseManifest.stories.length, 3);

      // スクロール先のパネルが上端まで来てから撮影したことを画素で確認する。
      const stable = baseManifest.stories.find((s) => s.id === "demo--stable");
      const shot = PNG.sync.read(fs.readFileSync(path.join(capBase, stable.screenshots.desktop.path)));
      const offset = (10 * shot.width + 100) * 4;
      assert.deepEqual([...shot.data.subarray(offset, offset + 3)], [51, 51, 51]);

      const r2 = runTool("capture.mjs", [
        "--storybook-dir", headSb,
        "--out-dir", capHead,
        "--viewports", "desktop:160x100",
      ]);
      assert.equal(r2.status, 0, r2.stderr);

      // 2 回目再撮影で別色を返す揺れを再現（head 1 回目と 2 回目が食い違う）
      writeMockStorybook(headSb, { variant: "head", flakyColor: "#00dd44" });

      // slow-play は play 完了後に変わるため changed、flaky は再撮影で食い違うため flaky、stable は unchanged
      const cmp = await compareCaptures({
        headDir: capHead,
        baseDir: capBase,
        headStorybookDir: headSb,
        baseStorybookDir: baseSb,
        outDir: cmpOut,
      });
      assert.equal(cmp.flakeCheck, true);
      const statusOf = new Map(cmp.entries.map((e) => [e.storyId, e.status]));
      assert.equal(statusOf.get("demo--slow-play"), "changed");
      assert.equal(statusOf.get("demo--flaky"), "flaky");
      assert.equal(statusOf.get("demo--stable"), "unchanged");

      // 比較ギャラリーで Unchanged <details> の開閉状態がモーダル開閉・検索で保持されること
      const cmpGal = path.join(tmpDir, "gal-cmp");
      const cmpGalRes = runTool("build-gallery.mjs", [
        "--compare-dir", cmpOut,
        "--head-dir", capHead,
        "--base-dir", capBase,
        "--out-dir", cmpGal,
      ]);
      assert.equal(cmpGalRes.status, 0, cmpGalRes.stderr);
      const galSrv = await startStaticServer(cmpGal);
      const { executablePath } = resolveChromiumExecutable(undefined);
      const galBrowser = await chromium.launch({
        executablePath,
        headless: true,
        args: ["--disable-dev-shm-usage", ...(process.getuid?.() === 0 ? ["--no-sandbox"] : [])],
      });
      try {
        const page = await galBrowser.newPage({ viewport: { width: 1280, height: 800 } });
        await page.goto(`${galSrv.baseUrl}/`, { waitUntil: "networkidle" });
        const summary = page.locator('details[data-details-kind="unchanged"] > summary');
        assert.equal(await page.locator('details[data-details-kind="unchanged"]').getAttribute("open"), null);
        await summary.click();
        assert.notEqual(await page.locator('details[data-details-kind="unchanged"]').getAttribute("open"), null);

        // モーダルを開いて閉じても Unchanged が開いたまま
        await page.locator('details[data-details-kind="unchanged"] [data-open-entry]').first().click();
        await page.locator('[data-modal-close]').click();
        assert.notEqual(await page.locator('details[data-details-kind="unchanged"]').getAttribute("open"), null);

        // 検索入力は初期状態で非表示、虫眼鏡ボタンで開き、検索しても Unchanged が開いたまま
        assert.equal(await page.locator("#gal-search-input").isVisible(), false);
        await page.locator("#gal-search-toggle").click();
        assert.equal(await page.locator("#gal-search-input").isVisible(), true);
        await page.locator("#gal-search-input").fill("Stable");
        assert.notEqual(await page.locator('details[data-details-kind="unchanged"]').getAttribute("open"), null);

        // 0 件のステータスはサマリ行に表示されず、並べて/スライド切替はヘッダに無く Changed カード内にある
        await page.locator("#gal-search-clear").click();
        const summaryText = await page.locator(".gal-summary-line").textContent();
        assert.equal(summaryText.includes("追加"), false);
        assert.equal(summaryText.includes("削除"), false);
        assert.equal(summaryText.includes("変更 1"), true);
        assert.equal(await page.locator(".gal-header [data-card-view]").count(), 0);
        assert.equal(await page.locator(".gal-compare-item [data-card-view]").count(), 4);

        // 390x844 スマホ幅で上部ヘッダが画面の 1/3 を超えず、最初の画像が初期画面に収まる
        await page.setViewportSize({ width: 390, height: 844 });
        const layout = await page.evaluate(() => {
          const header = document.querySelector(".gal-header")?.getBoundingClientRect();
          const img = document.querySelector("#gal-main img")?.getBoundingClientRect();
          return { headerHeight: header?.height || 0, imgTop: img?.top ?? Infinity };
        });
        assert.ok(layout.headerHeight <= 844 / 3, `headerHeight=${layout.headerHeight} should be <= ${844 / 3}`);
        assert.ok(layout.imgTop < 844, `first image top=${layout.imgTop} should be visible in 844px viewport`);

        // browserMismatch が設定されている場合は件数行に表示され、フッターには出ない
        await page.evaluate(() => {
          const orig = window.__GALLERY_DATA__;
          window.__GALLERY_DATA__ = { ...orig, browserMismatch: { base: "158.0.0.1", head: "159.0.0.0" } };
        });
        await page.addScriptTag({ path: path.join(TOOL_DIR, "template/app.js") });
        const mismatchSummary = await page.locator(".gal-summary-line").textContent();
        const mismatchFooter = await page.locator(".gal-footer").textContent();
        assert.equal(mismatchSummary.includes("ブラウザ版不一致 (158.0.0.1 / 159.0.0.0)"), true);
        assert.equal(mismatchFooter.includes("ブラウザ版"), false);
      } finally {
        await galBrowser.close();
        await galSrv.close();
      }

      // play 例外・console.error・WebSocket 試行をそれぞれ非 0 で検知すること
      for (const errKind of ["play-error", "console-error", "ws-attempt"]) {
        const errSb = path.join(tmpDir, `sb-${errKind}`);
        writeMockStorybook(errSb, { includeErrorStory: errKind });
        const errRes = runTool("capture.mjs", [
          "--storybook-dir", errSb,
          "--out-dir", path.join(tmpDir, `cap-${errKind}`),
          "--viewports", "desktop:160x100",
          "--filter", errKind,
        ]);
        assert.notEqual(errRes.status, 0, `${errKind} should fail non-zero`);
      }
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  },
);
