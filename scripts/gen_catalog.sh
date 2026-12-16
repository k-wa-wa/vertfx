#!/usr/bin/env bash
# Rust 側の製品カタログ（GENRES / Resources::catalog）から Storybook 用 JSON を生成する。
set -euo pipefail

cd "$(dirname "$0")/.."

if [ ! -f web/dist/index.html ]; then
  echo "web/dist/index.html が無いため先に Web UI をビルドする..."
  npm --prefix web run build
fi

mkdir -p web/src/stories
cargo run --release --quiet --bin vertfx -- catalog > web/src/stories/catalog.generated.json
echo "生成完了: web/src/stories/catalog.generated.json"
