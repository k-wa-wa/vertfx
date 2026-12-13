#!/usr/bin/env bash
# SVG 原本（web/icons/icon.svg）から PWA / iOS 用の PNG アイコンを書き出す。
set -euo pipefail

cd "$(dirname "$0")/.."

SRC="web/icons/icon.svg"
OUT_DIR="web/public/icons"
mkdir -p "$OUT_DIR"

if command -v chromium >/dev/null 2>&1; then
  CHROMIUM="chromium"
elif [ -x /run/current-system/sw/bin/chromium ]; then
  CHROMIUM="/run/current-system/sw/bin/chromium"
else
  echo "chromium が見つからない" >&2
  exit 1
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

SVG_DATA="$(base64 -w0 "$SRC")"
HTML="$TMP_DIR/render.html"
cat > "$HTML" <<EOF
<!doctype html>
<html>
<head>
<meta charset="utf-8">
<style>
  html, body {
    margin: 0;
    padding: 0;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: #0f1318;
  }
  img {
    display: block;
    width: 100vw;
    height: 100vh;
  }
</style>
</head>
<body>
  <img src="data:image/svg+xml;base64,${SVG_DATA}" alt="">
</body>
</html>
EOF

render_png() {
  local size="$1"
  local dest="$2"
  "$CHROMIUM" \
    --headless \
    --disable-gpu \
    --no-sandbox \
    --hide-scrollbars \
    --force-device-scale-factor=1 \
    --window-size="${size},${size}" \
    --screenshot="$dest" \
    "file://${HTML}" >/dev/null 2>&1
  echo "書き出した: ${dest} (${size}x${size})"
}

render_png 192 "$OUT_DIR/icon-192.png"
render_png 512 "$OUT_DIR/icon-512.png"
render_png 180 "$OUT_DIR/apple-touch-icon.png"
