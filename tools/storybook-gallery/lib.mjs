import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { chromium } from "playwright";

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".cjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".webp": "image/webp",
  ".gif": "image/gif",
  ".ico": "image/x-icon",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
  ".ttf": "font/ttf",
  ".otf": "font/otf",
  ".wasm": "application/wasm",
  ".webmanifest": "application/manifest+json; charset=utf-8",
  ".map": "application/json; charset=utf-8",
};

export function parseCliArgs(argv, { valueFlags = [], boolFlags = [] } = {}) {
  const values = new Map();
  const bools = new Set();
  const valueSet = new Set(valueFlags);
  const boolSet = new Set(boolFlags);

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "-h" || arg === "--help") {
      bools.add("help");
      continue;
    }
    if (!arg.startsWith("--")) {
      throw new Error(`未知の引数: ${arg}`);
    }
    const eqIdx = arg.indexOf("=");
    if (eqIdx !== -1) {
      const key = arg.slice(2, eqIdx);
      const val = arg.slice(eqIdx + 1);
      if (!valueSet.has(key)) {
        throw new Error(`未知のオプション: --${key}`);
      }
      if (val === "") {
        throw new Error(`--${key} の値が空である`);
      }
      values.set(key, val);
      continue;
    }
    const key = arg.slice(2);
    if (boolSet.has(key)) {
      bools.add(key);
      continue;
    }
    if (valueSet.has(key)) {
      if (i + 1 >= argv.length) {
        throw new Error(`--${key} に値が必要である`);
      }
      const next = argv[i + 1];
      if (next.startsWith("--")) {
        throw new Error(`--${key} の値が不足している（次のフラグ ${next} が渡された）`);
      }
      values.set(key, next);
      i += 1;
      continue;
    }
    throw new Error(`未知のオプション: --${key}`);
  }

  return { values, bools };
}

export function parseViewports(spec) {
  if (!spec || !spec.trim()) {
    throw new Error("--viewports は必須である（例: mobile:スマホ:390x844,desktop:PC:1280x800）");
  }
  const seen = new Set();
  const viewports = [];
  for (const raw of spec.split(",")) {
    const item = raw.trim();
    if (!item) continue;
    const parts = item.split(":");
    let name;
    let label;
    let sizeRaw;
    if (parts.length === 2) {
      [name, sizeRaw] = parts;
      label = name;
    } else if (parts.length === 3) {
      [name, label, sizeRaw] = parts;
    } else {
      throw new Error(`ビューポート指定の形式が不正: "${item}"（name:WxH または name:label:WxH）`);
    }
    if (!/^[a-zA-Z0-9_-]+$/.test(name)) {
      throw new Error(`ビューポート名が不正: "${name}"（英数字と _ - のみ使用可）`);
    }
    if (seen.has(name)) {
      throw new Error(`ビューポート名が重複している: "${name}"`);
    }
    seen.add(name);
    const match = /^(\d+)x(\d+)$/i.exec(sizeRaw.trim());
    if (!match) {
      throw new Error(`画面サイズが不正: "${sizeRaw}"（WxH 形式で指定すること）`);
    }
    const width = Number(match[1]);
    const height = Number(match[2]);
    if (!Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0) {
      throw new Error(`画面サイズは正の整数である必要がある: "${sizeRaw}"`);
    }
    viewports.push({ name, label: label.trim() || name, width, height });
  }
  if (viewports.length === 0) {
    throw new Error("--viewports に有効な画面幅が 1 つも無い");
  }
  return viewports;
}

export function safeStoryId(id) {
  const ascii = id.replace(/[^a-zA-Z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
  const hash = crypto.createHash("sha256").update(id).digest("hex").slice(0, 8);
  return ascii ? `${ascii}--${hash}` : `story--${hash}`;
}

export function resolveChromiumExecutable(explicitPath) {
  const sources = [
    { name: "--executable-path", value: explicitPath },
    { name: "PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH", value: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH },
    { name: "CHROMIUM_PATH", value: process.env.CHROMIUM_PATH },
  ];

  for (const src of sources) {
    if (src.value && src.value.trim() !== "") {
      const p = src.value.trim();
      if (!fs.existsSync(p)) {
        throw new Error(`${src.name} で指定されたブラウザが見つからない: ${p}`);
      }
      const stat = fs.statSync(p);
      if (!stat.isFile()) {
        throw new Error(`${src.name} で指定されたパスがファイルではない: ${p}`);
      }
      return { executablePath: p, source: src.name };
    }
  }

  const pwPath = chromium.executablePath();
  if (!pwPath || !fs.existsSync(pwPath)) {
    throw new Error(
      `Playwright 既定の Chromium が見つからない (${pwPath || "未解決"})。--executable-path または PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH を指定するか、npx playwright install chromium を実行すること`,
    );
  }
  return { executablePath: pwPath, source: "playwright-default" };
}

export async function launchResolvedChromium(explicitPath) {
  const { executablePath, source } = resolveChromiumExecutable(explicitPath);
  const isRoot = typeof process.getuid === "function" && process.getuid() === 0;
  const args = ["--disable-dev-shm-usage", ...(isRoot ? ["--no-sandbox"] : [])];
  try {
    const browser = await chromium.launch({
      executablePath,
      headless: true,
      args,
    });
    return { browser, executablePath, source };
  } catch (err) {
    throw new Error(
      `ブラウザ起動に失敗した (source=${source}, path=${executablePath}): ${err instanceof Error ? err.message : String(err)}`,
    );
  }
}

export function startStaticServer(rootDir) {
  const absRoot = path.resolve(rootDir);
  if (!fs.existsSync(absRoot) || !fs.statSync(absRoot).isDirectory()) {
    throw new Error(`配信ディレクトリが存在しない: ${rootDir}`);
  }
  const realRoot = fs.realpathSync(absRoot);

  const server = http.createServer((req, res) => {
    try {
      const reqUrl = new URL(req.url || "/", "http://127.0.0.1");
      let relPath = decodeURIComponent(reqUrl.pathname);
      if (relPath.startsWith("/")) relPath = relPath.slice(1);
      if (relPath === "" || relPath.endsWith("/")) {
        relPath += "index.html";
      }
      const target = path.resolve(realRoot, relPath);
      if (target !== realRoot && !target.startsWith(realRoot + path.sep)) {
        res.statusCode = 403;
        res.end("Forbidden");
        return;
      }
      if (!fs.existsSync(target) || !fs.statSync(target).isFile()) {
        res.statusCode = 404;
        res.end("Not Found");
        return;
      }
      const ext = path.extname(target).toLowerCase();
      res.statusCode = 200;
      res.setHeader("Content-Type", MIME_TYPES[ext] || "application/octet-stream");
      res.setHeader("Cache-Control", "no-store");
      fs.createReadStream(target).pipe(res);
    } catch (err) {
      res.statusCode = 500;
      res.end(err instanceof Error ? err.message : "Internal Server Error");
    }
  });

  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("静的サーバーのポートを取得できない"));
        return;
      }
      resolve({
        port: addr.port,
        baseUrl: `http://127.0.0.1:${addr.port}`,
        close: () =>
          new Promise((resClose, rejClose) => {
            server.close((err) => (err ? rejClose(err) : resClose()));
          }),
      });
    });
  });
}

export function loadManifest(dir, label = "manifest") {
  if (!dir || !fs.existsSync(dir) || !fs.statSync(dir).isDirectory()) {
    throw new Error(`${label} ディレクトリが存在しない: ${dir}`);
  }
  const manifestPath = path.join(dir, "manifest.json");
  if (!fs.existsSync(manifestPath) || !fs.statSync(manifestPath).isFile()) {
    throw new Error(`${label} の manifest.json が存在しない: ${manifestPath}`);
  }
  let parsed;
  try {
    parsed = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
  } catch (err) {
    throw new Error(
      `${label} の manifest.json を解析できない (${manifestPath}): ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  if (!parsed || typeof parsed !== "object" || !Array.isArray(parsed.stories) || !Array.isArray(parsed.viewports)) {
    throw new Error(`${label} の manifest.json の形式が不正である: ${manifestPath}`);
  }
  return parsed;
}

export function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true });
}
