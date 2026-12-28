#!/usr/bin/env bash
# Mac で Raspberry Pi 5 用 SD イメージへ Wi-Fi・ホスト名を設定して書き込む。
# 前提: Mac に Nix と sops の鍵（nuage-cluster を復号できるもの）があること。
# bash 3.2 と BSD 系コマンドで動作する。

set -euo pipefail
umask 077

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
HELPER="$SCRIPT_DIR/sd_image_config.py"
REPO="k-wa-wa/vertfx"
ARTIFACT_NAME="vertfx-raspi5-sd-image"
SOPS_FILE="${VERTFX_SOPS_FILE:-$HOME/ghq/github.com/k-wa-wa/nuage-cluster/scripts/secrets.yaml}"

LOCAL_IMAGE=""
PR_NUM=""
RUN_ID=""

usage() {
  cat <<'EOF'
使い方:
  ./scripts/flash_sd.sh                # master の最新の成功した sd-image を取得して焼く
  ./scripts/flash_sd.sh --pr <番号>    # 指定 PR の最新の成功した sd-image を取得して焼く
  ./scripts/flash_sd.sh --run <ID>     # 指定 run の sd-image を取得して焼く
  ./scripts/flash_sd.sh --image <パス> # 手元の .img または .img.zst を焼く
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --image)
      LOCAL_IMAGE="${2:-}"
      shift 2
      ;;
    --pr)
      PR_NUM="${2:-}"
      shift 2
      ;;
    --run)
      RUN_ID="${2:-}"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "エラー: 不明な引数: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

SPEC_COUNT=0
[ -n "$LOCAL_IMAGE" ] && SPEC_COUNT=$((SPEC_COUNT + 1))
[ -n "$PR_NUM" ] && SPEC_COUNT=$((SPEC_COUNT + 1))
[ -n "$RUN_ID" ] && SPEC_COUNT=$((SPEC_COUNT + 1))
if [ "$SPEC_COUNT" -gt 1 ]; then
  echo "エラー: --image / --pr / --run は同時に指定できません" >&2
  exit 1
fi

if [ "$(uname -s)" != "Darwin" ]; then
  echo "エラー: このスクリプトは macOS 専用です" >&2
  exit 1
fi

if ! command -v nix >/dev/null 2>&1; then
  echo "エラー: nix が見つかりません" >&2
  exit 1
fi

if ! command -v python3 >/dev/null 2>&1; then
  echo "エラー: python3 が見つかりません" >&2
  exit 1
fi

# 1. 外付けの物理ディスクだけを一覧に出して選ぶ
DISK_LIST="$(python3 "$HELPER" list-disks)"
if [ -z "$DISK_LIST" ]; then
  echo "エラー: 外付けの物理ディスクが見つかりません。SD カードを差し込んで再実行してください" >&2
  exit 1
fi

echo "=== 書き込み先の外付けディスク ==="
IDX=0
DISK_IDS=""
DISK_LINES=""
while IFS= read -r line; do
  [ -z "$line" ] && continue
  IDX=$((IDX + 1))
  dev_id="$(printf '%s' "$line" | cut -f1)"
  size_str="$(printf '%s' "$line" | cut -f2)"
  name_str="$(printf '%s' "$line" | cut -f3)"
  printf "  %d) /dev/%s  %s  %s\n" "$IDX" "$dev_id" "$size_str" "$name_str"
  DISK_IDS="$DISK_IDS$dev_id"$'\n'
  DISK_LINES="$DISK_LINES$dev_id ($size_str, $name_str)"$'\n'
done <<EOF
$DISK_LIST
EOF

SELECTED_NUM=""
while :; do
  printf "番号を入力 [1-%d]: " "$IDX"
  IFS= read -r SELECTED_NUM
  case "$SELECTED_NUM" in
    ''|*[!0-9]*)
      echo "1〜$IDX の番号を入力してください"
      continue
      ;;
  esac
  if [ "$SELECTED_NUM" -ge 1 ] && [ "$SELECTED_NUM" -le "$IDX" ]; then
    break
  fi
  echo "1〜$IDX の番号を入力してください"
done

DISK="$(printf '%s' "$DISK_IDS" | sed -n "${SELECTED_NUM}p")"
DISK_DESC="$(printf '%s' "$DISK_LINES" | sed -n "${SELECTED_NUM}p")"

# 2. SSID・パスワード・ホスト名を最初にまとめて入力する
WIFI_SSID=""
WIFI_PASS=""
WIFI_HIDDEN="0"
while :; do
  printf "Wi-Fi SSID（空欄なら Wi-Fi 設定なし）: "
  IFS= read -r WIFI_SSID
  if [ -z "$WIFI_SSID" ]; then
    break
  fi
  if printf '%s' "$WIFI_SSID" | python3 "$HELPER" validate-ssid; then
    while :; do
      printf "Wi-Fi パスワード（非表示・空欄ならオープン）: "
      IFS= read -r -s WIFI_PASS
      printf "\n"
      if printf '%s' "$WIFI_PASS" | python3 "$HELPER" validate-password; then
        break
      fi
    done
    printf "隠し SSID ですか？ [y/N]: "
    IFS= read -r hidden_ans
    case "$hidden_ans" in
      y|Y|yes|YES) WIFI_HIDDEN="1" ;;
      *) WIFI_HIDDEN="0" ;;
    esac
    break
  fi
done

DEVICE_HOSTNAME="vertfx"
while :; do
  printf "ホスト名（空欄なら vertfx）: "
  IFS= read -r raw_host
  if [ -z "$raw_host" ]; then
    DEVICE_HOSTNAME="vertfx"
    break
  fi
  if printf '%s' "$raw_host" | python3 "$HELPER" validate-hostname; then
    DEVICE_HOSTNAME="$raw_host"
    break
  fi
done

# 3. 消去するディスクの名前と容量を見せて最終確認
echo ""
echo "=== 確認 ==="
echo "  消去して書き込むディスク: /dev/$DISK_DESC"
echo "  ホスト名: $DEVICE_HOSTNAME"
if [ -n "$WIFI_SSID" ]; then
  echo "  Wi-Fi SSID: $WIFI_SSID（隠し SSID: $WIFI_HIDDEN）"
else
  echo "  Wi-Fi 設定: なし"
fi
if [ -n "$LOCAL_IMAGE" ]; then
  echo "  イメージ: $LOCAL_IMAGE"
elif [ -n "$PR_NUM" ]; then
  echo "  イメージ: PR #$PR_NUM の最新の成功した sd-image"
elif [ -n "$RUN_ID" ]; then
  echo "  イメージ: run $RUN_ID の sd-image"
else
  echo "  イメージ: master の最新の成功した sd-image"
fi
printf "\n/dev/%s の内容はすべて消去されます。続行しますか？ [y/N]: " "$DISK"
IFS= read -r confirm
case "$confirm" in
  y|Y|yes|YES) ;;
  *)
    echo "中止しました"
    exit 0
    ;;
esac

# 一時作業ディレクトリ（中断時もパスワード入りイメージごと確実に消す）
WORKDIR="$(mktemp -d "${TMPDIR:-/tmp}/vertfx-flash.XXXXXX")"
chmod 700 "$WORKDIR"
cleanup() {
  rm -rf "$WORKDIR"
}
trap cleanup EXIT INT TERM

# 4. イメージの取得（または手元イメージの展開）
IMG_PATH="$WORKDIR/sd.img"
if [ -n "$LOCAL_IMAGE" ]; then
  if [ ! -f "$LOCAL_IMAGE" ]; then
    echo "エラー: イメージファイルが見つかりません: $LOCAL_IMAGE" >&2
    exit 1
  fi
  echo "イメージを準備しています: $LOCAL_IMAGE"
  case "$LOCAL_IMAGE" in
    *.zst)
      nix shell nixpkgs#zstd -c zstd -dc "$LOCAL_IMAGE" > "$IMG_PATH"
      ;;
    *)
      cp "$LOCAL_IMAGE" "$IMG_PATH"
      ;;
  esac
  chmod 600 "$IMG_PATH"
else
  if [ ! -f "$SOPS_FILE" ]; then
    echo "エラー: sops の秘密ファイルが見つかりません: $SOPS_FILE" >&2
    exit 1
  fi
  TOKEN="$(nix shell nixpkgs#sops -c sops -d --extract '["github_access_token"]' "$SOPS_FILE")"
  if [ -z "$TOKEN" ]; then
    echo "エラー: github_access_token を取得できませんでした" >&2
    exit 1
  fi

  # run ID と Artifact 情報を取得
  API_BASE="https://api.github.com/repos/$REPO"
  META_FILE="$WORKDIR/meta.txt"
  GH_TOKEN_INTERNAL="$TOKEN" python3 - "$API_BASE" "$ARTIFACT_NAME" "$PR_NUM" "$RUN_ID" "$META_FILE" <<'PYEOF'
import json, os, sys, urllib.request

api_base, artifact_name, pr_num, run_id, meta_file = sys.argv[1:]
token = os.environ["GH_TOKEN_INTERNAL"]

def get_json(url):
    req = urllib.request.Request(
        url,
        headers={
            "Authorization": f"Bearer {token}",
            "Accept": "application/vnd.github+json",
            "User-Agent": "vertfx-flash-sd",
        },
    )
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read().decode("utf-8"))

chosen_run = None
if run_id:
    chosen_run = get_json(f"{api_base}/actions/runs/{run_id}")
elif pr_num:
    pr = get_json(f"{api_base}/pulls/{pr_num}")
    branch = pr["head"]["ref"]
    head_sha = pr["head"]["sha"]
    runs = get_json(f"{api_base}/actions/workflows/sd-image.yml/runs?event=pull_request&status=success&per_page=30")
    for r in runs.get("workflow_runs", []):
        if r.get("head_sha") == head_sha:
            chosen_run = r
            break
    if not chosen_run:
        for r in runs.get("workflow_runs", []):
            if r.get("head_branch") == branch:
                chosen_run = r
                break
else:
    runs = get_json(f"{api_base}/actions/workflows/sd-image.yml/runs?branch=master&status=success&per_page=20")
    if runs.get("workflow_runs"):
        chosen_run = runs["workflow_runs"][0]

if not chosen_run:
    sys.stderr.write("エラー: 条件に合う成功した sd-image ワークフローが見つかりません\n")
    sys.exit(1)

artifacts = get_json(f"{api_base}/actions/runs/{chosen_run['id']}/artifacts").get("artifacts", [])
art = next((a for a in artifacts if a.get("name") == artifact_name and not a.get("expired")), None)
if not art:
    sys.stderr.write(f"エラー: run {chosen_run['id']} に有効な Artifact ({artifact_name}) がありません\n")
    sys.exit(1)

with open(meta_file, "w", encoding="utf-8") as f:
    f.write(f"{art['id']}\n{chosen_run['id']}\n{chosen_run['head_sha']}\n{chosen_run['created_at']}\n")
PYEOF

  ART_ID="$(sed -n '1p' "$META_FILE")"
  USED_RUN_ID="$(sed -n '2p' "$META_FILE")"
  USED_SHA="$(sed -n '3p' "$META_FILE")"
  USED_DATE="$(sed -n '4p' "$META_FILE")"
  echo "取得対象: run=$USED_RUN_ID commit=$USED_SHA created=$USED_DATE"

  DL_URL="$(curl -sS -o /dev/null -w '%{redirect_url}' -H "Authorization: Bearer $TOKEN" "$API_BASE/actions/artifacts/$ART_ID/zip")"
  unset TOKEN
  if [ -z "$DL_URL" ]; then
    echo "エラー: Artifact のダウンロード URL を取得できませんでした" >&2
    exit 1
  fi

  ZIP_PATH="$WORKDIR/artifact.zip"
  nix shell nixpkgs#aria2 -c aria2c -x16 -s16 -d "$WORKDIR" -o artifact.zip "$DL_URL"
  unzip -o "$ZIP_PATH" -d "$WORKDIR/extracted"
  ZST_FILE="$(find "$WORKDIR/extracted" -maxdepth 2 -name '*.img.zst' | head -n 1)"
  RAW_IMG_FILE="$(find "$WORKDIR/extracted" -maxdepth 2 -name '*.img' | head -n 1)"
  if [ -n "$ZST_FILE" ]; then
    nix shell nixpkgs#zstd -c zstd -dc "$ZST_FILE" > "$IMG_PATH"
  elif [ -n "$RAW_IMG_FILE" ]; then
    cp "$RAW_IMG_FILE" "$IMG_PATH"
  else
    echo "エラー: Artifact 内に .img / .img.zst が見つかりません" >&2
    exit 1
  fi
  chmod 600 "$IMG_PATH"
fi

# 5. ext4 区画へホスト名・Wi-Fi 設定を書き込み、読み返しと e2fsck -fn で検証する
echo "イメージにホスト名・Wi-Fi 設定を書き込み、検証しています..."
printf '%s\0%s\0%s\0%s' "$DEVICE_HOSTNAME" "$WIFI_SSID" "$WIFI_PASS" "$WIFI_HIDDEN" | \
  nix shell nixpkgs#e2fsprogs -c python3 "$HELPER" inject --image "$IMG_PATH"
unset WIFI_PASS

# 6. SD カードへ書き込んで取り出す
echo "/dev/$DISK をアンマウントして書き込みます..."
diskutil unmountDisk "/dev/$DISK"
sudo dd if="$IMG_PATH" of="/dev/r$DISK" bs=4m
sync
diskutil eject "/dev/$DISK"
echo "完了しました。SD カードを取り外せます。"
