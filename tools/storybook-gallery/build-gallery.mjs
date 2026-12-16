#!/usr/bin/env node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { compareCaptures } from "./compare.mjs";
import { ensureDir, loadManifest, parseCliArgs } from "./lib.mjs";

const TEMPLATE_DIR = new URL("./template", import.meta.url).pathname;

function usage() {
  console.log(`Usage: build-gallery.mjs [OPTIONS]

単体モード:
  --capture-dir <dir>        単体撮影結果ディレクトリ（manifest.json を含む）

比較モード:
  --compare-dir <dir>        compare.mjs の出力ディレクトリ（comparison.json を含む）
  --head-dir <dir>           head 側撮影結果（--compare-dir 省略時は必須、併用時は上書き）
  --base-dir <dir>           base 側撮影結果（--empty-base と排他）
  --empty-base               空ベース（全件 added）

共通オプション:
  --out-dir <dir>            必須: 静的ギャラリー出力ディレクトリ
  --storybook-url <url>      Storybook の URL（既定: ../storybook/）
  --title <title>            ギャラリータイトル（既定: Storybook Gallery）
  -h, --help                 ヘルプを表示`);
}

function normalizeStorybookUrl(raw) {
  const url = (raw || "../storybook/").trim();
  if (url.endsWith("/") || url.endsWith(".html")) return url;
  return `${url}/`;
}

function copyPng(srcAbs, outDir, relDest) {
  if (!fs.existsSync(srcAbs) || !fs.statSync(srcAbs).isFile()) {
    throw new Error(`参照画像が見つからない: ${srcAbs}`);
  }
  const destAbs = path.join(outDir, relDest);
  ensureDir(path.dirname(destAbs));
  fs.copyFileSync(srcAbs, destAbs);
  return relDest;
}

function writeTemplateFiles(outDir, galleryData) {
  ensureDir(outDir);
  for (const file of ["index.html", "style.css", "app.js"]) {
    fs.copyFileSync(path.join(TEMPLATE_DIR, file), path.join(outDir, file));
  }
  const jsonText = `${JSON.stringify(galleryData, null, 2)}\n`;
  fs.writeFileSync(path.join(outDir, "data.json"), jsonText);
  fs.writeFileSync(
    path.join(outDir, "data.js"),
    `window.__GALLERY_DATA__ = ${jsonText.trimEnd()};\n`,
  );
}

function buildSingleGallery({ captureDir, outDir, storybookUrl, title }) {
  const manifest = loadManifest(captureDir, "capture");
  const entries = [];
  for (const story of manifest.stories) {
    for (const [vpName, shot] of Object.entries(story.screenshots || {})) {
      const srcAbs = path.join(captureDir, shot.path);
      const relAsset = path.posix.join("assets", "single", vpName, `${story.safeId}.png`);
      copyPng(srcAbs, outDir, relAsset);
      entries.push({
        key: `${story.id}::${vpName}`,
        storyId: story.id,
        title: story.title,
        name: story.name,
        viewport: vpName,
        src: relAsset,
        width: shot.width,
        height: shot.height,
      });
    }
  }
  writeTemplateFiles(outDir, {
    version: 1,
    mode: "single",
    title,
    generatedAt: new Date().toISOString(),
    storybookUrl,
    browser: manifest.browser || null,
    viewports: manifest.viewports,
    entries,
  });
  return { mode: "single", count: entries.length };
}

function loadComparisonJson(compareDir) {
  if (!fs.existsSync(compareDir) || !fs.statSync(compareDir).isDirectory()) {
    throw new Error(`--compare-dir が存在しない: ${compareDir}`);
  }
  const cmpPath = path.join(compareDir, "comparison.json");
  if (!fs.existsSync(cmpPath) || !fs.statSync(cmpPath).isFile()) {
    throw new Error(`comparison.json が見つからない: ${cmpPath}`);
  }
  let parsed;
  try {
    parsed = JSON.parse(fs.readFileSync(cmpPath, "utf8"));
  } catch (err) {
    throw new Error(`comparison.json を解析できない: ${err instanceof Error ? err.message : String(err)}`);
  }
  if (!parsed || typeof parsed !== "object" || !Array.isArray(parsed.entries) || !Array.isArray(parsed.viewports)) {
    throw new Error(`comparison.json の形式が不正である: ${cmpPath}`);
  }
  return parsed;
}

async function buildCompareGallery({
  compareDir,
  headDirArg,
  baseDirArg,
  emptyBaseFlag,
  outDir,
  storybookUrl,
  title,
}) {
  let tmpCompareDir = null;
  try {
    let resolvedCompareDir = compareDir;
    let comparison;

    if (compareDir) {
      comparison = loadComparisonJson(compareDir);
    } else {
      if (!headDirArg) {
        throw new Error("比較モードには --compare-dir または --head-dir が必須である");
      }
      if ((baseDirArg && emptyBaseFlag) || (!baseDirArg && !emptyBaseFlag)) {
        throw new Error("--base-dir と --empty-base はどちらか一方だけを必須で指定する");
      }
      tmpCompareDir = fs.mkdtempSync(path.join(os.tmpdir(), "sb-compare-"));
      resolvedCompareDir = tmpCompareDir;
      comparison = await compareCaptures({
        headDir: headDirArg,
        baseDir: baseDirArg || null,
        emptyBase: emptyBaseFlag,
        outDir: resolvedCompareDir,
      });
    }

    const headDir = headDirArg || comparison.headDir;
    const emptyBase = emptyBaseFlag || Boolean(comparison.emptyBase);
    const baseDir = emptyBase ? null : baseDirArg || comparison.baseDir;

    if (!headDir || !fs.existsSync(headDir)) {
      throw new Error(`head ディレクトリが見つからない: ${headDir}`);
    }
    const headManifest = loadManifest(headDir, "head");
    if (!emptyBase) {
      if (!baseDir || !fs.existsSync(baseDir)) {
        throw new Error(`base ディレクトリが見つからない: ${baseDir}`);
      }
      loadManifest(baseDir, "base");
    }

    const entries = [];
    for (const item of comparison.entries) {
      const key = `${item.storyId}::${item.viewport}`;
      const baseItem = {
        key,
        storyId: item.storyId,
        title: item.title,
        name: item.name,
        viewport: item.viewport,
        status: item.status,
        sizeChanged: Boolean(item.sizeChanged),
        diffPixels: item.diffPixels,
        diffRatio: item.diffRatio,
        totalPixels: item.totalPixels,
      };

      if (item.status === "unchanged" || item.status === "added") {
        // 容量最適化: unchanged と added は head 画像 1 枚だけを含める
        const headAsset = copyPng(
          path.join(headDir, item.head.path),
          outDir,
          path.posix.join("assets", "head", item.viewport, `${item.safeId}.png`),
        );
        entries.push({
          ...baseItem,
          head: { src: headAsset, width: item.head.width, height: item.head.height },
        });
      } else if (item.status === "removed") {
        const baseAsset = copyPng(
          path.join(baseDir, item.base.path),
          outDir,
          path.posix.join("assets", "base", item.viewport, `${item.safeId}.png`),
        );
        entries.push({
          ...baseItem,
          base: { src: baseAsset, width: item.base.width, height: item.base.height },
        });
      } else if (item.status === "changed" || item.status === "flaky") {
        const baseAsset = copyPng(
          path.join(baseDir, item.base.path),
          outDir,
          path.posix.join("assets", "base", item.viewport, `${item.safeId}.png`),
        );
        const headAsset = copyPng(
          path.join(headDir, item.head.path),
          outDir,
          path.posix.join("assets", "head", item.viewport, `${item.safeId}.png`),
        );
        const diffAsset = copyPng(
          path.join(resolvedCompareDir, item.diff.path),
          outDir,
          path.posix.join("assets", "diff", item.viewport, `${item.safeId}.png`),
        );
        entries.push({
          ...baseItem,
          base: { src: baseAsset, width: item.base.width, height: item.base.height },
          head: { src: headAsset, width: item.head.width, height: item.head.height },
          diff: { src: diffAsset, width: item.diff.width, height: item.diff.height },
        });
      } else {
        throw new Error(`未知の比較ステータス: ${item.status}`);
      }
    }

    writeTemplateFiles(outDir, {
      version: 1,
      mode: "compare",
      title,
      generatedAt: new Date().toISOString(),
      storybookUrl,
      emptyBase,
      flakeCheck: Boolean(comparison.flakeCheck),
      browserMismatch: comparison.browserMismatch || null,
      browser: headManifest.browser || null,
      counts: comparison.counts,
      viewports: comparison.viewports,
      entries,
    });
    return { mode: "compare", counts: comparison.counts };
  } finally {
    if (tmpCompareDir) {
      fs.rmSync(tmpCompareDir, { recursive: true, force: true });
    }
  }
}

async function main() {
  const { values, bools } = parseCliArgs(process.argv.slice(2), {
    valueFlags: [
      "capture-dir",
      "compare-dir",
      "head-dir",
      "base-dir",
      "out-dir",
      "storybook-url",
      "title",
    ],
    boolFlags: ["empty-base"],
  });

  if (bools.has("help")) {
    usage();
    return;
  }

  const outDir = values.get("out-dir");
  if (!outDir) {
    throw new Error("--out-dir は必須である");
  }

  const captureDir = values.get("capture-dir") || null;
  const compareDir = values.get("compare-dir") || null;
  const headDir = values.get("head-dir") || null;
  const baseDir = values.get("base-dir") || null;
  const emptyBase = bools.has("empty-base");

  const hasSingle = Boolean(captureDir);
  const hasCompare = Boolean(compareDir || headDir || baseDir || emptyBase);

  if (hasSingle && hasCompare) {
    throw new Error("単体モード (--capture-dir) と比較モード (--compare-dir / --head-dir / --base-dir / --empty-base) は同時に指定できない");
  }
  if (!hasSingle && !hasCompare) {
    throw new Error("モードが未指定である。--capture-dir（単体）または --compare-dir / --head-dir（比較）を指定すること");
  }

  const storybookUrl = normalizeStorybookUrl(values.get("storybook-url"));
  const title = values.get("title") || "Storybook Gallery";

  if (hasSingle) {
    const res = buildSingleGallery({ captureDir, outDir, storybookUrl, title });
    console.log(`単体ギャラリー生成完了: ${res.count} 枚 -> ${outDir}`);
  } else {
    const res = await buildCompareGallery({
      compareDir,
      headDirArg: headDir,
      baseDirArg: baseDir,
      emptyBaseFlag: emptyBase,
      outDir,
      storybookUrl,
      title,
    });
    console.log(
      `比較ギャラリー生成完了: changed=${res.counts.changed}, added=${res.counts.added}, removed=${res.counts.removed}, flaky=${res.counts.flaky}, unchanged=${res.counts.unchanged} -> ${outDir}`,
    );
  }
}

main().catch((err) => {
  console.error(`❌ ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
});
