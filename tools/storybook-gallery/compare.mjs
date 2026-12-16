#!/usr/bin/env node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import pixelmatch from "pixelmatch";
import { PNG } from "pngjs";
import { captureStorybook } from "./capture.mjs";
import { ensureDir, loadManifest, parseCliArgs } from "./lib.mjs";

function usage() {
  console.log(`Usage: compare.mjs [OPTIONS]

Options:
  --head-dir <capture-dir>           必須: head 側の撮影結果ディレクトリ
  --base-dir <capture-dir>           base 側の撮影結果ディレクトリ（--empty-base と排他）
  --empty-base                       空の base として全件 added 扱いにする（--base-dir と排他）
  --head-storybook-dir <dir>         揺れ検知用 head Storybook 静的ビルド（--base-storybook-dir と対で指定）
  --base-storybook-dir <dir>         揺れ検知用 base Storybook 静的ビルド（--head-storybook-dir と対で指定）
  --out-dir <dir>                    必須: comparison.json と diff/ の出力先
  --threshold <float>                pixelmatch の色差閾値（既定: 0.1）
  --max-diff-pixels <n>              許容差分画素数（既定: 20）
  --max-diff-ratio <float>           許容差分画素割合（既定: 0.0001）
  --concurrency <n>                  再撮影の並列数（既定: 4）
  --executable-path <path>           再撮影で使う Chromium 実行パス
  -h, --help                         ヘルプを表示`);
}

function padRgbaTopLeft(srcPng, targetW, targetH) {
  if (srcPng.width === targetW && srcPng.height === targetH) {
    return srcPng.data;
  }
  const buf = Buffer.alloc(targetW * targetH * 4, 0);
  const rowBytes = srcPng.width * 4;
  for (let y = 0; y < srcPng.height; y += 1) {
    const srcOffset = y * rowBytes;
    const dstOffset = y * targetW * 4;
    srcPng.data.copy(buf, dstOffset, srcOffset, srcOffset + rowBytes);
  }
  return buf;
}

function diffPngFiles(basePath, headPath, threshold) {
  const basePng = PNG.sync.read(fs.readFileSync(basePath));
  const headPng = PNG.sync.read(fs.readFileSync(headPath));
  const sizeChanged = basePng.width !== headPng.width || basePng.height !== headPng.height;
  const width = Math.max(basePng.width, headPng.width);
  const height = Math.max(basePng.height, headPng.height);
  const baseBuf = padRgbaTopLeft(basePng, width, height);
  const headBuf = padRgbaTopLeft(headPng, width, height);
  const diffPng = new PNG({ width, height });

  const diffPixels = pixelmatch(baseBuf, headBuf, diffPng.data, width, height, {
    threshold,
    includeAA: false,
  });
  const totalPixels = width * height;
  const diffRatio = totalPixels > 0 ? diffPixels / totalPixels : 0;

  return {
    width,
    height,
    sizeChanged,
    diffPixels,
    totalPixels,
    diffRatio,
    diffPng,
  };
}

function isWithinTolerance(cmp, maxDiffPixels, maxDiffRatio) {
  return !cmp.sizeChanged && cmp.diffPixels <= maxDiffPixels && cmp.diffRatio <= maxDiffRatio;
}

function buildPairMap(manifest) {
  const map = new Map();
  for (const story of manifest.stories) {
    for (const [vpName, shot] of Object.entries(story.screenshots || {})) {
      map.set(`${story.id}\0${vpName}`, {
        storyId: story.id,
        safeId: story.safeId,
        title: story.title,
        name: story.name,
        viewport: vpName,
        shot,
      });
    }
  }
  return map;
}

function mergeViewports(baseManifest, headManifest) {
  const list = [];
  const seen = new Set();
  for (const vp of headManifest.viewports || []) {
    if (!seen.has(vp.name)) {
      seen.add(vp.name);
      list.push(vp);
    }
  }
  for (const vp of baseManifest?.viewports || []) {
    if (!seen.has(vp.name)) {
      seen.add(vp.name);
      list.push(vp);
    }
  }
  return list;
}

export async function compareCaptures({
  headDir,
  baseDir = null,
  emptyBase = false,
  headStorybookDir = null,
  baseStorybookDir = null,
  outDir,
  threshold = 0.1,
  maxDiffPixels = 20,
  maxDiffRatio = 0.0001,
  concurrency = 4,
  executablePath,
}) {
  if (!headDir) {
    throw new Error("--head-dir は必須である");
  }
  if ((baseDir && emptyBase) || (!baseDir && !emptyBase)) {
    throw new Error("--base-dir と --empty-base はどちらか一方だけを必須で指定する");
  }
  if ((headStorybookDir && !baseStorybookDir) || (!headStorybookDir && baseStorybookDir)) {
    throw new Error("--head-storybook-dir と --base-storybook-dir は両方指定するか、両方省略する");
  }
  if (!outDir) {
    throw new Error("--out-dir は必須である");
  }

  const headManifest = loadManifest(headDir, "head");
  const baseManifest = emptyBase ? null : loadManifest(baseDir, "base");

  let browserMismatch = null;
  if (baseManifest) {
    const baseVer = baseManifest.browser?.version || "unknown";
    const headVer = headManifest.browser?.version || "unknown";
    if (baseVer !== headVer) {
      browserMismatch = { base: baseVer, head: headVer };
      console.error(
        `⚠️ ブラウザ版が base (${baseVer}) と head (${headVer}) で一致しない`,
      );
    }
  }

  const viewports = mergeViewports(baseManifest, headManifest);
  const baseMap = baseManifest ? buildPairMap(baseManifest) : new Map();
  const headMap = buildPairMap(headManifest);

  const allKeys = [...new Set([...baseMap.keys(), ...headMap.keys()])];
  const entries = [];
  const candidates = [];

  for (const key of allKeys) {
    const baseItem = baseMap.get(key);
    const headItem = headMap.get(key);

    if (!baseItem && headItem) {
      entries.push({
        storyId: headItem.storyId,
        safeId: headItem.safeId,
        title: headItem.title,
        name: headItem.name,
        viewport: headItem.viewport,
        status: "added",
        head: headItem.shot,
      });
      continue;
    }

    if (baseItem && !headItem) {
      entries.push({
        storyId: baseItem.storyId,
        safeId: baseItem.safeId,
        title: baseItem.title,
        name: baseItem.name,
        viewport: baseItem.viewport,
        status: "removed",
        base: baseItem.shot,
      });
      continue;
    }

    const baseAbs = path.join(baseDir, baseItem.shot.path);
    const headAbs = path.join(headDir, headItem.shot.path);
    if (!fs.existsSync(baseAbs)) {
      throw new Error(`base 画像が見つからない: ${baseAbs}`);
    }
    if (!fs.existsSync(headAbs)) {
      throw new Error(`head 画像が見つからない: ${headAbs}`);
    }

    const cmp = diffPngFiles(baseAbs, headAbs, threshold);
    if (isWithinTolerance(cmp, maxDiffPixels, maxDiffRatio)) {
      entries.push({
        storyId: headItem.storyId,
        safeId: headItem.safeId,
        title: headItem.title,
        name: headItem.name,
        viewport: headItem.viewport,
        status: "unchanged",
        diffPixels: cmp.diffPixels,
        diffRatio: cmp.diffRatio,
        totalPixels: cmp.totalPixels,
        base: baseItem.shot,
        head: headItem.shot,
      });
    } else {
      candidates.push({
        key,
        baseItem,
        headItem,
        baseAbs,
        headAbs,
        cmp,
      });
    }
  }

  let flakeCheck = false;
  if (candidates.length > 0 && headStorybookDir && baseStorybookDir) {
    flakeCheck = true;
    const targetPairs = new Set(candidates.map((c) => c.key));
    const recheckVps = viewports.filter((vp) =>
      candidates.some((c) => c.headItem.viewport === vp.name),
    );
    const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "sb-flake-"));
    try {
      const baseRecheckDir = path.join(tmpRoot, "base");
      const headRecheckDir = path.join(tmpRoot, "head");
      const baseRecheckManifest = await captureStorybook({
        storybookDir: baseStorybookDir,
        outDir: baseRecheckDir,
        viewports: recheckVps,
        concurrency,
        executablePath,
        locale: baseManifest?.locale ?? headManifest.locale ?? "ja-JP",
        timezone: baseManifest?.timezone ?? headManifest.timezone ?? "Asia/Tokyo",
        targetPairs,
      });
      const headRecheckManifest = await captureStorybook({
        storybookDir: headStorybookDir,
        outDir: headRecheckDir,
        viewports: recheckVps,
        concurrency,
        executablePath,
        locale: headManifest.locale ?? "ja-JP",
        timezone: headManifest.timezone ?? "Asia/Tokyo",
        targetPairs,
      });
      const baseRecheckMap = buildPairMap(baseRecheckManifest);
      const headRecheckMap = buildPairMap(headRecheckManifest);

      for (const cand of candidates) {
        const b2 = baseRecheckMap.get(cand.key);
        const h2 = headRecheckMap.get(cand.key);
        if (!b2 || !h2) {
          throw new Error(`揺れ再撮影で対象ペアが欠損した: ${cand.key}`);
        }
        const bSelf = diffPngFiles(cand.baseAbs, path.join(baseRecheckDir, b2.shot.path), threshold);
        const hSelf = diffPngFiles(cand.headAbs, path.join(headRecheckDir, h2.shot.path), threshold);
        const baseStable = isWithinTolerance(bSelf, maxDiffPixels, maxDiffRatio);
        const headStable = isWithinTolerance(hSelf, maxDiffPixels, maxDiffRatio);
        cand.status = baseStable && headStable ? "changed" : "flaky";
        cand.selfDiff = {
          baseStable,
          baseDiffPixels: bSelf.diffPixels,
          headStable,
          headDiffPixels: hSelf.diffPixels,
        };
      }
    } finally {
      fs.rmSync(tmpRoot, { recursive: true, force: true });
    }
  } else if (headStorybookDir && baseStorybookDir) {
    flakeCheck = true;
  }

  ensureDir(outDir);
  for (const cand of candidates) {
    const status = cand.status || "changed";
    const diffRel = path.posix.join("diff", cand.headItem.viewport, `${cand.headItem.safeId}.png`);
    const diffAbs = path.join(outDir, diffRel);
    ensureDir(path.dirname(diffAbs));
    fs.writeFileSync(diffAbs, PNG.sync.write(cand.cmp.diffPng));

    entries.push({
      storyId: cand.headItem.storyId,
      safeId: cand.headItem.safeId,
      title: cand.headItem.title,
      name: cand.headItem.name,
      viewport: cand.headItem.viewport,
      status,
      sizeChanged: cand.cmp.sizeChanged,
      diffPixels: cand.cmp.diffPixels,
      diffRatio: cand.cmp.diffRatio,
      totalPixels: cand.cmp.totalPixels,
      ...(cand.selfDiff ? { selfDiff: cand.selfDiff } : {}),
      base: cand.baseItem.shot,
      head: cand.headItem.shot,
      diff: {
        path: diffRel,
        width: cand.cmp.width,
        height: cand.cmp.height,
      },
    });
  }

  const counts = {
    changed: 0,
    added: 0,
    removed: 0,
    flaky: 0,
    unchanged: 0,
  };
  for (const e of entries) {
    counts[e.status] += 1;
  }

  const comparison = {
    version: 1,
    comparedAt: new Date().toISOString(),
    emptyBase,
    flakeCheck,
    browserMismatch,
    thresholds: {
      threshold,
      maxDiffPixels,
      maxDiffRatio,
    },
    headDir: path.resolve(headDir),
    baseDir: baseDir ? path.resolve(baseDir) : null,
    viewports,
    counts,
    entries,
  };

  fs.writeFileSync(path.join(outDir, "comparison.json"), `${JSON.stringify(comparison, null, 2)}\n`);
  return comparison;
}

async function main() {
  const { values, bools } = parseCliArgs(process.argv.slice(2), {
    valueFlags: [
      "head-dir",
      "base-dir",
      "head-storybook-dir",
      "base-storybook-dir",
      "out-dir",
      "threshold",
      "max-diff-pixels",
      "max-diff-ratio",
      "concurrency",
      "executable-path",
    ],
    boolFlags: ["empty-base"],
  });

  if (bools.has("help")) {
    usage();
    return;
  }

  const threshold = Number(values.get("threshold") ?? "0.1");
  const maxDiffPixels = Number(values.get("max-diff-pixels") ?? "20");
  const maxDiffRatio = Number(values.get("max-diff-ratio") ?? "0.0001");
  const concurrency = Number(values.get("concurrency") ?? "4");

  if (!Number.isFinite(threshold) || threshold < 0 || threshold > 1) {
    throw new Error(`--threshold が不正: ${values.get("threshold")}`);
  }
  if (!Number.isInteger(maxDiffPixels) || maxDiffPixels < 0) {
    throw new Error(`--max-diff-pixels が不正: ${values.get("max-diff-pixels")}`);
  }
  if (!Number.isFinite(maxDiffRatio) || maxDiffRatio < 0) {
    throw new Error(`--max-diff-ratio が不正: ${values.get("max-diff-ratio")}`);
  }
  if (!Number.isInteger(concurrency) || concurrency <= 0) {
    throw new Error(`--concurrency が不正: ${values.get("concurrency")}`);
  }

  const res = await compareCaptures({
    headDir: values.get("head-dir"),
    baseDir: values.get("base-dir") ?? null,
    emptyBase: bools.has("empty-base"),
    headStorybookDir: values.get("head-storybook-dir") ?? null,
    baseStorybookDir: values.get("base-storybook-dir") ?? null,
    outDir: values.get("out-dir"),
    threshold,
    maxDiffPixels,
    maxDiffRatio,
    concurrency,
    executablePath: values.get("executable-path"),
  });

  console.log(
    `比較完了: changed=${res.counts.changed}, added=${res.counts.added}, removed=${res.counts.removed}, flaky=${res.counts.flaky}, unchanged=${res.counts.unchanged} (flakeCheck=${res.flakeCheck})`,
  );
}

if (import.meta.url === `file://${process.argv[1]}` || fs.realpathSync(process.argv[1]) === fs.realpathSync(new URL(import.meta.url).pathname)) {
  main().catch((err) => {
    console.error(`❌ ${err instanceof Error ? err.message : String(err)}`);
    process.exit(1);
  });
}
