#!/usr/bin/env bash
# Web UI とサーバーをまとめてビルドする。`nix develop -c scripts/build.sh` で使う。
set -euo pipefail

cd "$(dirname "$0")/.."
npm --prefix web ci
npm --prefix web run build
cargo build --release
echo "built: target/release/vertfx"
