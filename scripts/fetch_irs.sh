#!/usr/bin/env bash
# キャビネットの IR（CC0）を取得して irs/ に置く。出典とライセンスは irs/README.md にある。
# zip を取って SHA256 を確かめ、48kHz の WAV のうち使うものだけを分かる名前で取り出す。
set -euo pipefail

cd "$(dirname "$0")/.."
mkdir -p irs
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

# extract <zip> <zip 内のパス> <irs/ に置く名前>
extract() {
  python3 -I - "${work}/$1" "$2" "irs/$3" <<'PY'
import sys, zipfile
src, member, dst = sys.argv[1:4]
with zipfile.ZipFile(src) as z, z.open(member) as f, open(dst, "wb") as out:
    out.write(f.read())
print("extracted:", dst)
PY
}

fetch_zip Emerald-Pack-1.0.zip a5b3eeea4816bf94d85182341877b42876dfa0cd6c2c570cf6761933b0c79d70
fetch_zip JestersBrutalPack_1.0.zip 299dc053f01ebd1e980459adc48f9c6b8a8c7af91917b4f946512eefdbb311ea

# Emerald Pack: Marshall 1960AX（Celestion G12M Greenback）
E="Emerald Pack 1.0/Impulses/48kHz"
extract Emerald-Pack-1.0.zip "${E}/1_Nacho_Guacamole_48.wav" "01-greenback-sm57-a.wav"
extract Emerald-Pack-1.0.zip "${E}/2_Pickle_Punisher_48.wav" "02-greenback-sm57-b.wav"
extract Emerald-Pack-1.0.zip "${E}/3_Wasabi_Warrior_48.wav" "03-greenback-sm57-c.wav"
extract Emerald-Pack-1.0.zip "${E}/4_Pesto_Paladin_48.wav" "04-greenback-e606.wav"
extract Emerald-Pack-1.0.zip "${E}/5_Don_Spinacio_48.wav" "05-greenback-sm57-lower.wav"
extract Emerald-Pack-1.0.zip "${E}/6_Kill_Dill_48.wav" "06-greenback-e606-lower.wav"

# Jester's Brutal Pack: Behringer BG412S（スピーカーを差し替えたもの）。マイク 1 本のものから
B="Jesters_Brutal_Pack_1.0/Impulses/48kHz"
extract JestersBrutalPack_1.0.zip "${B}/1_Cookie_Monster.wav" "07-v30-sm57.wav"
extract JestersBrutalPack_1.0.zip "${B}/2_Darth_Genocider.wav" "08-dv77-sm57.wav"
extract JestersBrutalPack_1.0.zip "${B}/11_Wumbo.wav" "09-rockdriver-sm57.wav"
