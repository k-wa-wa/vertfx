#!/usr/bin/env bash
# キャビネットの IR（CC0）を取得して resources/irs/ に置く。出典とライセンスは resources/irs/README.md にある。
# zip を取って SHA256 を確かめ、48kHz の WAV のうち使うものだけを分かる名前で取り出す。
set -euo pipefail

cd "$(dirname "$0")/.."
mkdir -p resources/irs
work="$(mktemp -d)"
trap 'rm -rf "${work}"' EXIT

BASE="https://www.jester-dyne-productions.com/content/files/2023/04"

fetch_zip() {
  local name="$1" sha="$2"
  curl -sSfL -o "${work}/${name}" "${BASE}/${name}"
  if ! echo "${sha}  ${work}/${name}" | sha256sum -c --status; then
    echo "SHA256 が一致しない: ${name}" >&2
    exit 1
  fi
}

# extract <zip> <zip 内のパス> <resources/irs/ に置く名前>
extract() {
  python3 -I - "${work}/$1" "$2" "resources/irs/$3" <<'PY'
import sys, zipfile
src, member, dst = sys.argv[1:4]
with zipfile.ZipFile(src) as z, z.open(member) as f, open(dst, "wb") as out:
    out.write(f.read())
print("extracted:", dst)
PY
}

fetch_zip Emerald-Pack-1.0.zip a5b3eeea4816bf94d85182341877b42876dfa0cd6c2c570cf6761933b0c79d70

# Emerald Pack: Marshall 1960AX（Celestion G12M Greenback）
E="Emerald Pack 1.0/Impulses/48kHz"
extract Emerald-Pack-1.0.zip "${E}/1_Nacho_Guacamole_48.wav" "01-greenback-sm57-a.wav"
extract Emerald-Pack-1.0.zip "${E}/4_Pesto_Paladin_48.wav" "04-greenback-e606.wav"
