#!/usr/bin/env bash
# Web UI のビルド・整形・静的検査・テスト・型検査をまとめて実行する（CI と同じ）。
set -euo pipefail

cd "$(dirname "$0")/.."

echo "Web UI の依存を入れてビルドする..."
npm --prefix web ci
npm --prefix web run build

echo "Rust の整形を確認する..."
cargo fmt --check

echo "Rust の静的検査（clippy）を実行する..."
cargo clippy --release --workspace --all-targets -- -D warnings

echo "Rust のテスト（release）を実行する..."
cargo test --release --workspace

echo "Web UI の i18n 検査と型検査を実行する..."
npm --prefix web run i18n:verify
npm --prefix web run typecheck

echo "Storybook ギャラリーツールのテストを実行する..."
npm --prefix tools/storybook-gallery ci
npm --prefix tools/storybook-gallery test

echo "CI スクリプトの構文・単体テストを実行する..."
PYTHONDONTWRITEBYTECODE=1 python3 -m py_compile scripts/ci_publish_cache.py scripts/ci_cleanup_cache.py scripts/test_ci_cache.py
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest scripts/test_ci_cache.py

# Chromium が開発環境に含まれる Linux（PR の CI を含む）で実行する。
if [[ "$(uname -s)" == Linux ]]; then
  echo "配線画面のマウス・タッチ操作を検査する..."
  cargo build --release
  node --test tools/storybook-gallery/canvas.test.mjs
fi
