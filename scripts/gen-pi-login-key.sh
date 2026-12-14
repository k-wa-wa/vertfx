#!/usr/bin/env bash
set -euo pipefail

# Raspberry Pi 5 調査版イメージへ root で SSH ログインするための鍵（ed25519）を新しく作る。
# 秘密鍵は SOPS で暗号化して secrets/pi-login-key.yaml の pi_debug_ssh_key に保存し、
# 公開鍵を標準出力へ表示する（nix/raspi5-debug.nix の authorizedKeys.keys に貼る）。
# 平文の秘密鍵は一時ディレクトリにだけ置き、終了時に必ず消す。
#
# 使い方: bash scripts/gen-pi-login-key.sh

OUT=secrets/pi-login-key.yaml
NAME=pi_debug_ssh_key

if [ ! -f .sops.yaml ] || [ ! -f nix/raspi5-debug.nix ]; then
  echo "エラー: リポジトリルートで実行する" >&2
  exit 1
fi
for cmd in sops jq ssh-keygen; do
  if ! command -v "$cmd" > /dev/null; then
    echo "エラー: $cmd が見つからない" >&2
    exit 1
  fi
done

umask 077
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

ssh-keygen -q -t ed25519 -N "" -C vertfx-pi-debug -f "$TMP/key"

mkdir -p "$(dirname "$OUT")"
# コマンド引数に秘密鍵を載せないよう、JSON 文字列として一時ファイル経由で暗号化する。
jq -Rs . "$TMP/key" > "$TMP/value.json"
jq -n --arg n "$NAME" --slurpfile v "$TMP/value.json" '{($n): $v[0]}' > "$TMP/plain.json"
sops encrypt --filename-override "$OUT" --input-type json --output-type yaml "$TMP/plain.json" > "$TMP/enc.yaml"
mv "$TMP/enc.yaml" "$OUT"

PUB=$(cut -d' ' -f1,2 "$TMP/key.pub" | sed 's/$/ vertfx-pi-debug/')
echo "秘密鍵を $OUT に暗号化して保存した"
echo "公開鍵（nix/raspi5-debug.nix の users.users.root.openssh.authorizedKeys.keys に設定する）:"
echo "$PUB"
