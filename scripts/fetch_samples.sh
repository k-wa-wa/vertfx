#!/usr/bin/env bash
# サンプル音源（CC0）を取得して resources/samples/ に置く。出典とライセンスは resources/samples/README.md にある。
set -euo pipefail

cd "$(dirname "$0")/.."
mkdir -p resources/samples
COMMIT=cd4e940e13eebb378c193d3313754a74f34ff817
BASE="https://raw.githubusercontent.com/danieljfarrell/dry-guitar-samples/${COMMIT}"

fetch() {
  local src="$1" dst="$2" sha="$3"
  if [ -f "resources/samples/${dst}" ] && echo "${sha}  resources/samples/${dst}" | sha256sum -c --status; then
    echo "ok: resources/samples/${dst}"
    return
  fi
  curl -sSfL -o "resources/samples/${dst}.tmp" "${BASE}/${src}"
  if ! echo "${sha}  resources/samples/${dst}.tmp" | sha256sum -c --status; then
    rm -f "resources/samples/${dst}.tmp"
    echo "SHA256 が一致しない: ${src}" >&2
    exit 1
  fi
  mv "resources/samples/${dst}.tmp" "resources/samples/${dst}"
  echo "fetched: resources/samples/${dst}"
}

fetch "Riff%201.wav" riff1.wav 66d8ad132212fae19a7814cbe96b5b4a503f37360e3b5312f4ed080992f3b4a6
fetch "Riff%202.wav" riff2.wav 2a5c57b4af710716559b78547bfbe6fafa65b357ca96e54ce55f77689ef0785b
fetch "Riff%203.wav" riff3.wav 8d55c0a06233d069b1a5cba1df2dfb36dd7f00b860e965e9d29b9d4751a6e27d
fetch "Riff%204.wav" riff4.wav 36418311352e6f290d0d0158e7f16f485e7367cb8c09f6fc0ee0e3e4413871c1
