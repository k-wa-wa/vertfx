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

echo "Web UI の型検査を実行する..."
npm --prefix web run typecheck

echo "Storybook ギャラリーツールのテストを実行する..."
npm --prefix tools/storybook-gallery ci
npm --prefix tools/storybook-gallery test
