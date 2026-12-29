#!/usr/bin/env bash
# Web UI のビルド・整形・静的検査・テスト・型検査をまとめて実行する（CI と同じ）。
set -euo pipefail

cd "$(dirname "$0")/.."

echo "リポジトリの構造（ファイルサイズ・手引きのパス）を検査する..."
PYTHONDONTWRITEBYTECODE=1 python3 -m py_compile scripts/check_structure.py scripts/test_check_structure.py
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest scripts/test_check_structure.py
PYTHONDONTWRITEBYTECODE=1 python3 scripts/check_structure.py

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
node --test web/src/statusSelectors.test.mjs
node --test web/src/looperWaves.test.mjs
node --test web/src/thermal.test.mjs

echo "Storybook ギャラリーツールのテストを実行する..."
npm --prefix tools/storybook-gallery ci
npm --prefix tools/storybook-gallery test

echo "CI・SD 書き込みスクリプトの構文・単体テストを実行する..."
bash -n scripts/flash_sd.sh
PYTHONDONTWRITEBYTECODE=1 python3 -m py_compile scripts/ci_publish_cache.py scripts/ci_cleanup_cache.py scripts/test_ci_cache.py scripts/sd_image_config.py scripts/test_sd_image_config.py
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest scripts/test_ci_cache.py
if [[ "$(uname -s)" == Linux ]]; then
  VERTFX_REQUIRE_E2FSPROGS=1 PYTHONDONTWRITEBYTECODE=1 python3 -m unittest scripts/test_sd_image_config.py
else
  PYTHONDONTWRITEBYTECODE=1 python3 -m unittest scripts/test_sd_image_config.py
fi

echo "Faust イメージのタグ同期を確認する..."
python3 - <<'PY'
import hashlib, re
from pathlib import Path

content = Path("docker/faust.Dockerfile").read_bytes()
m = re.search(rb"^ARG FAUST_VERSION=([^\s]+)", content, re.M)
assert m, "FAUST_VERSION が docker/faust.Dockerfile に見つからない"
tag = f"{m.group(1).decode()}-{hashlib.sha256(content).hexdigest()[:12]}"
expected = f"FROM ghcr.io/k-wa-wa/vertfx-faust:{tag} AS faust-builder"
dockerfile = Path("Dockerfile").read_text(encoding="utf-8")
assert expected in dockerfile, f"Dockerfile の faust-builder が {expected} と一致しない"
PY

# Chromium が開発環境に含まれる Linux（PR の CI を含む）で実行する。
if [[ "$(uname -s)" == Linux ]]; then
  echo "配線画面のマウス・タッチ操作を検査する..."
  cargo build --release
  node --test tools/storybook-gallery/canvas.test.mjs
fi
