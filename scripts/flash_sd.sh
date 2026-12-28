#!/usr/bin/env bash
# Mac で Raspberry Pi 5 用 SD イメージへ Wi-Fi・ホスト名を設定して書き込む。
# 前提: Mac に Nix と sops の鍵（nuage-cluster を復号できるもの）があること。
# bash 3.2 と BSD 系コマンドで動作する。
# macOS の bash 3.2 は変数名の直後の全角文字まで変数名として読むため、全角文字が続くところは ${VAR} と書く。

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

require_value() {
  if [ $# -lt 2 ] || [ -z "$2" ]; then
    echo "エラー: $1 には空でない値を指定してください" >&2
    usage >&2
    exit 1
  fi
}

while [ $# -gt 0 ]; do
  case "$1" in
    --image)
      require_value "$1" "${2:-}"
      LOCAL_IMAGE="$2"
      shift 2
      ;;
    --pr)
      require_value "$1" "${2:-}"
      PR_NUM="$2"
      shift 2
      ;;
    --run)
      require_value "$1" "${2:-}"
      RUN_ID="$2"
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

# コマンドラインツールが無い Mac の /usr/bin/python3 は案内を出すだけなので、実際に動くかで選ぶ
if python3 -c '' >/dev/null 2>&1; then
  USE_SYSTEM_PYTHON=1
else
  USE_SYSTEM_PYTHON=0
fi
run_py() {
  if [ "$USE_SYSTEM_PYTHON" = 1 ]; then
    python3 "$@"
  else
    nix shell nixpkgs#python3 -c python3 "$@"
  fi
}

# 一時作業ディレクトリ（中断時もパスワード入りイメージごと確実に消す）
WORKDIR="$(mktemp -d "${TMPDIR:-/tmp}/vertfx-flash.XXXXXX")"
chmod 700 "$WORKDIR"
FINISHED=0
SUDO_KEEPALIVE_PID=""
cleanup() {
  if [ -n "$SUDO_KEEPALIVE_PID" ]; then
    kill "$SUDO_KEEPALIVE_PID" 2>/dev/null || true
    SUDO_KEEPALIVE_PID=""
  fi
  rm -rf "$WORKDIR"
}
# bash 3.2 は未定義変数などで止まると $? が 0 のまま EXIT に来るので、最後まで進んだかで判断する
on_exit() {
  status=$?
  cleanup
  if [ "$FINISHED" != 1 ] && [ "$status" -eq 0 ]; then
    status=1
  fi
  exit "$status"
}
trap on_exit EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM
trap 'cleanup; exit 129' HUP

# 1. 外付けの物理ディスクだけを一覧に出して選ぶ
DISK_LIST="$(run_py "$HELPER" list-disks)"
if [ -z "$DISK_LIST" ]; then
  echo "エラー: 外付けの物理ディスクが見つかりません。SD カードを差し込んで再実行してください" >&2
  exit 1
fi

echo "=== 書き込み先の外付けディスク ==="
IDX=0
DISK_IDS=""
DISK_SIZES=""
DISK_NAMES=""
DISK_LINES=""
while IFS= read -r line; do
  [ -z "$line" ] && continue
  IDX=$((IDX + 1))
  dev_id="$(printf '%s' "$line" | cut -f1)"
  raw_size="$(printf '%s' "$line" | cut -f2)"
  size_str="$(printf '%s' "$line" | cut -f3)"
  label_str="$(printf '%s' "$line" | cut -f4)"
  name_str="$(printf '%s' "$line" | cut -f5)"
  printf "  %d) /dev/%s  %s  %s\n" "$IDX" "$dev_id" "$size_str" "$label_str"
  DISK_IDS="$DISK_IDS$dev_id"$'\n'
  DISK_SIZES="$DISK_SIZES$raw_size"$'\n'
  DISK_NAMES="$DISK_NAMES$name_str"$'\n'
  DISK_LINES="$DISK_LINES$dev_id ($size_str, $label_str)"$'\n'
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
DISK_SIZE="$(printf '%s' "$DISK_SIZES" | sed -n "${SELECTED_NUM}p")"
DISK_NAME="$(printf '%s' "$DISK_NAMES" | sed -n "${SELECTED_NUM}p")"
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
  if printf '%s' "$WIFI_SSID" | run_py "$HELPER" validate-ssid; then
    while :; do
      printf "Wi-Fi パスワード（非表示・空欄ならオープン）: "
      IFS= read -r -s WIFI_PASS
      printf "\n"
      if printf '%s' "$WIFI_PASS" | run_py "$HELPER" validate-password; then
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
  if printf '%s' "$raw_host" | run_py "$HELPER" validate-hostname; then
    DEVICE_HOSTNAME="$raw_host"
    break
  fi
done

# 3. リモートの場合は最終確認の前に Artifact のメタ情報（commit・日時）を確定して見せる
TOKEN=""
ART_ID=""
USED_RUN_ID=""
USED_SHA=""
USED_DATE=""
API_BASE="https://api.github.com/repos/$REPO"

if [ -n "$LOCAL_IMAGE" ]; then
  if [ ! -f "$LOCAL_IMAGE" ]; then
    echo "エラー: イメージファイルが見つかりません: $LOCAL_IMAGE" >&2
    exit 1
  fi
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

  META_FILE="$WORKDIR/meta.txt"
  GH_TOKEN_INTERNAL="$TOKEN" run_py - "$REPO" "$API_BASE" "$ARTIFACT_NAME" "$PR_NUM" "$RUN_ID" "$META_FILE" <<'PYEOF'
import json, os, sys, urllib.request

repo, api_base, artifact_name, pr_num, run_id, meta_file = sys.argv[1:]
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

def head_repo_name(run):
    hr = run.get("head_repository") or {}
    return hr.get("full_name") or ""

chosen_run = None
if run_id:
    chosen_run = get_json(f"{api_base}/actions/runs/{run_id}")
elif pr_num:
    pr = get_json(f"{api_base}/pulls/{pr_num}")
    head_sha = pr["head"]["sha"]
    pr_repo = (pr.get("head") or {}).get("repo") or {}
    want_repo = pr_repo.get("full_name") or ""
    runs = get_json(f"{api_base}/actions/workflows/sd-image.yml/runs?event=pull_request&status=success&per_page=30")
    for r in runs.get("workflow_runs", []):
        if r.get("head_sha") == head_sha and head_repo_name(r) == want_repo:
            chosen_run = r
            break
    if not chosen_run:
        sys.stderr.write(
            f"エラー: PR #{pr_num} の先頭 commit ({head_sha}) に対する成功した sd-image 実行が見つかりません\n"
        )
        sys.exit(1)
else:
    candidates = []
    for ev in ("push", "workflow_dispatch"):
        runs = get_json(
            f"{api_base}/actions/workflows/sd-image.yml/runs?branch=master&event={ev}&status=success&per_page=20"
        )
        for r in runs.get("workflow_runs", []):
            if head_repo_name(r) == repo and r.get("head_branch") == "master":
                candidates.append(r)
    candidates.sort(key=lambda r: r.get("created_at") or "", reverse=True)
    if candidates:
        chosen_run = candidates[0]

if not chosen_run:
    sys.stderr.write("エラー: 条件に合う成功した sd-image ワークフローが見つかりません\n")
    sys.exit(1)

artifacts = get_json(f"{api_base}/actions/runs/{chosen_run['id']}/artifacts").get("artifacts", [])
art = next((a for a in artifacts if a.get("name") == artifact_name and not a.get("expired")), None)
if not art:
    sys.stderr.write(f"エラー: run {chosen_run['id']} に有効な Artifact ({artifact_name}) がありません\n")
    sys.exit(1)

with open(meta_file, "w", encoding="utf-8") as f:
    f.write(
        f"{art['id']}\n{chosen_run['id']}\n{chosen_run['head_sha']}\n"
        f"{chosen_run['created_at']}\n{chosen_run.get('event','')}\n{head_repo_name(chosen_run)}\n"
    )
PYEOF

  ART_ID="$(sed -n '1p' "$META_FILE")"
  USED_RUN_ID="$(sed -n '2p' "$META_FILE")"
  USED_SHA="$(sed -n '3p' "$META_FILE")"
  USED_DATE="$(sed -n '4p' "$META_FILE")"
  USED_EVENT="$(sed -n '5p' "$META_FILE")"
  USED_REPO="$(sed -n '6p' "$META_FILE")"
fi

# 4. 消去するディスクの名前と容量、およびイメージ情報を見せて最終確認
echo ""
echo "=== 確認 ==="
echo "  消去して書き込むディスク: /dev/$DISK_DESC"
echo "  ホスト名: $DEVICE_HOSTNAME"
if [ -n "$WIFI_SSID" ]; then
  if [ "$WIFI_HIDDEN" = 1 ]; then
    echo "  Wi-Fi SSID: ${WIFI_SSID}（隠し SSID）"
  else
    echo "  Wi-Fi SSID: $WIFI_SSID"
  fi
else
  echo "  Wi-Fi 設定: なし"
fi
if [ -n "$LOCAL_IMAGE" ]; then
  echo "  イメージ: $LOCAL_IMAGE"
else
  echo "  イメージ: run=$USED_RUN_ID commit=$USED_SHA created=$USED_DATE event=$USED_EVENT repo=$USED_REPO"
fi
printf "\n/dev/%s の内容はすべて消去されます。続行しますか？ [y/N]: " "$DISK"
IFS= read -r confirm
case "$confirm" in
  y|Y|yes|YES) ;;
  *)
    echo "中止しました"
    FINISHED=1
    exit 0
    ;;
esac

# 書き込みに使う sudo もここで済ませ、ダウンロードの間に期限が切れないように保つ
echo "SD カードへの書き込みに管理者権限を使います（Mac のパスワード）"
sudo -v
while kill -0 $$ 2>/dev/null && sudo -n -v 2>/dev/null; do sleep 60; done &
SUDO_KEEPALIVE_PID=$!

# 5. イメージの取得（または手元イメージの展開）
IMG_PATH="$WORKDIR/sd.img"
if [ -n "$LOCAL_IMAGE" ]; then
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
  # 展開後のイメージは大きいので、元のファイルは先に消して空きを確保する
  rm -rf "$ZIP_PATH" "$WORKDIR/extracted"
fi

# 6. ext4 区画へホスト名・Wi-Fi 設定を書き込み、読み返しと e2fsck -fn で検証する
echo "イメージにホスト名・Wi-Fi 設定を書き込み、検証しています..."
printf '%s\0%s\0%s\0%s' "$DEVICE_HOSTNAME" "$WIFI_SSID" "$WIFI_PASS" "$WIFI_HIDDEN" | \
  nix shell nixpkgs#e2fsprogs -c bash -c 'if python3 -c "" >/dev/null 2>&1; then exec python3 "$@"; else exec nix shell nixpkgs#python3 -c python3 "$@"; fi' _ "$HELPER" inject --image "$IMG_PATH" --tmp-dir "$WORKDIR"
unset WIFI_PASS

# 7. 書き込み直前にディスクが選択時と同一であることを再確認する
run_py "$HELPER" verify-disk "$DISK" "$DISK_NAME" "$DISK_SIZE"

# 8. SD カードへ書き込んで取り出す
echo "/dev/$DISK をアンマウントして書き込みます..."
diskutil unmountDisk "/dev/$DISK"
sudo /bin/dd if="$IMG_PATH" of="/dev/r$DISK" bs=4194304
sync
diskutil eject "/dev/$DISK"
echo "完了しました。SD カードを取り外せます。"
FINISHED=1
