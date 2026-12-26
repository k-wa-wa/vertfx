#!/usr/bin/env bash
# ワークツリーごとの開発サーバー（Vite ホットリロード + vertfx serve）を起動する。
#
# 8787〜8797 のうち空いているポートを 1 つ選び、Vite を 0.0.0.0:<ポート> で公開する。
# vertfx serve は 127.0.0.1:0（空きポート）で起動し、Vite から /api と /ws を転送する。
#
# 使い方:
#   ./scripts/dev.sh
#   VERTFX_WIFI_FAKE=ap ./scripts/dev.sh
#   ./scripts/dev.sh --wifi-fake client --system-fake
#   ./scripts/dev.sh --live-demo
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
SCRIPT_PATH="${SCRIPT_DIR}/$(basename "$0")"
cd "${SCRIPT_DIR}/.."

usage() {
  cat <<'EOF'
使い方: ./scripts/dev.sh [--wifi-fake ap|client] [--system-fake] [--audio-fake hxstomp] [--live-demo]

オプション:
  --wifi-fake <ap|client>  Wi-Fi 設定画面の擬似モードを指定する（環境変数 VERTFX_WIFI_FAKE でも可）
  --system-fake            システム設定の擬似モードを有効にする（環境変数 VERTFX_SYSTEM_FAKE=1 でも可）
  --audio-fake <hxstomp>   HX Stomp をつないだときの入出力の一覧をまねる（環境変数 VERTFX_AUDIO_FAKE でも可）
  --live-demo              画面から踏む足元スイッチと、見本のパッチ・曲で始める（環境変数 VERTFX_LIVE_DEMO=1 でも可）
                           保存先は live-demo.patches.json（消せば見本からやり直せる）
  -h, --help               このヘルプを表示する
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --wifi-fake)
      if [ $# -lt 2 ]; then
        echo "エラー: --wifi-fake には ap または client を指定する" >&2
        exit 1
      fi
      export VERTFX_WIFI_FAKE="$2"
      shift 2
      ;;
    --wifi-fake=*)
      export VERTFX_WIFI_FAKE="${1#*=}"
      shift
      ;;
    --system-fake)
      export VERTFX_SYSTEM_FAKE=1
      shift
      ;;
    --live-demo)
      export VERTFX_LIVE_DEMO=1
      shift
      ;;
    --audio-fake)
      if [ $# -lt 2 ]; then
        echo "エラー: --audio-fake には hxstomp を指定する" >&2
        exit 1
      fi
      export VERTFX_AUDIO_FAKE="$2"
      shift 2
      ;;
    --audio-fake=*)
      export VERTFX_AUDIO_FAKE="${1#*=}"
      shift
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

if [ -n "${VERTFX_WIFI_FAKE:-}" ]; then
  case "${VERTFX_WIFI_FAKE}" in
    ap|client) ;;
    *)
      echo "エラー: VERTFX_WIFI_FAKE は ap または client を指定する（現在: ${VERTFX_WIFI_FAKE}）" >&2
      exit 1
      ;;
  esac
fi

case "${VERTFX_AUDIO_FAKE:-}" in
  ""|hxstomp) ;;
  *)
    echo "エラー: VERTFX_AUDIO_FAKE は hxstomp を指定する（現在: ${VERTFX_AUDIO_FAKE}）" >&2
    exit 1
    ;;
esac

case "${VERTFX_LIVE_DEMO:-}" in
  ""|0) ;;
  1)
    # 普段の配線を見本で置き換えないよう、別のファイルを使う（保存は live-demo.patches.json に入る）
    export VERTFX_GRAPH="${VERTFX_GRAPH:-$PWD/live-demo.json}"
    ;;
  *)
    echo "エラー: VERTFX_LIVE_DEMO は 1 を指定する（現在: ${VERTFX_LIVE_DEMO}）" >&2
    exit 1
    ;;
esac

# nix develop 外から実行された場合は自動で nix develop に入り直す
if ! command -v faust >/dev/null 2>&1 || ! command -v cargo >/dev/null 2>&1 || ! command -v npm >/dev/null 2>&1; then
  if command -v nix >/dev/null 2>&1; then
    exec nix develop -c bash "$SCRIPT_PATH" ${VERTFX_WIFI_FAKE:+--wifi-fake "$VERTFX_WIFI_FAKE"}
  fi
  echo "エラー: faust / cargo / npm が見つからない（nix develop の中で実行する）" >&2
  exit 1
fi

if [ ! -d web/node_modules ]; then
  echo "Web UI の依存パッケージを入れる..."
  npm --prefix web ci
fi
if [ ! -f web/dist/index.html ]; then
  echo "バイナリ埋め込み用の Web UI を初回ビルドする..."
  npm --prefix web run build
fi

echo "vertfx サーバーをビルドする..."
cargo build --release

TMP=$(mktemp -d)
SERVER_LOG="$TMP/server.log"
: > "$SERVER_LOG"

SERVER_PID=""
VITE_PID=""
TAIL_PID=""
LOCK_OPEN=0

is_alive() {
  local pid=$1
  [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null || return 1
  local st
  st=$(ps -o stat= -p "$pid" 2>/dev/null | tr -d ' ') || return 1
  [ -n "$st" ] && [ "${st#Z}" = "$st" ]
}

release_port_lock() {
  if [ "$LOCK_OPEN" -eq 1 ]; then
    exec 9>&- || true
    LOCK_OPEN=0
  fi
}

cleanup() {
  local code=$?
  trap - EXIT INT TERM
  release_port_lock
  for pid in "$VITE_PID" "$SERVER_PID" "$TAIL_PID"; do
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null || true
    fi
  done
  for pid in "$VITE_PID" "$SERVER_PID" "$TAIL_PID"; do
    if [ -n "$pid" ]; then
      wait "$pid" 2>/dev/null || true
    fi
  done
  rm -rf "$TMP"
  exit "$code"
}
trap cleanup EXIT INT TERM

VERTFX_BIN="${CARGO_TARGET_DIR:-target}/release/vertfx"
NO_COLOR=1 VERTFX_LISTEN="127.0.0.1:0" "$VERTFX_BIN" serve > "$SERVER_LOG" 2>&1 &
SERVER_PID=$!

tail -n +1 -f "$SERVER_LOG" &
TAIL_PID=$!

BACKEND_ADDR=""
for _ in $(seq 1 100); do
  if ! is_alive "$SERVER_PID"; then
    echo "エラー: vertfx serve の起動に失敗した" >&2
    exit 1
  fi
  BACKEND_ADDR=$(sed -n 's/.*http:\/\/\(127\.0\.0\.1:[0-9]*\)\/.*/\1/p' "$SERVER_LOG" | head -n 1 || true)
  if [ -n "$BACKEND_ADDR" ]; then
    break
  fi
  sleep 0.1
done

if [ -z "$BACKEND_ADDR" ]; then
  echo "エラー: vertfx serve の待ち受けアドレスを取得できなかった" >&2
  exit 1
fi

# 同時起動時に同じポートを選ばないよう、ポート選択から Vite が待ち受けを始めるまでロックする
LOCK_FILE="${XDG_RUNTIME_DIR:-/tmp}/vertfx-dev-${UID}.lock"
exec 9>"$LOCK_FILE"
LOCK_OPEN=1
python3 -c 'import fcntl; fcntl.flock(9, fcntl.LOCK_EX)'

UI_PORT=$(python3 -c '
import socket, sys
for port in range(8787, 8798):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as c:
        if c.connect_ex(("127.0.0.1", port)) == 0:
            continue
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        try:
            s.bind(("0.0.0.0", port))
            print(port)
            sys.exit(0)
        except OSError:
            continue
sys.exit(1)
') || {
  echo "エラー: 8787〜8797 のポートがすべて使用中である" >&2
  exit 1
}

BRANCH="${VERTFX_DEV_BRANCH:-$(git rev-parse --abbrev-ref HEAD 2>/dev/null || true)}"
LAN_HOST="${VERTFX_DEV_LAN_HOST:-192.168.5.252}"

(
  cd web
  exec 9>&-
  exec env \
    VERTFX_DEV_BACKEND="http://${BACKEND_ADDR}" \
    VERTFX_DEV_BRANCH="$BRANCH" \
    ./node_modules/.bin/vite --host 0.0.0.0 --port "$UI_PORT" --strictPort
) &
VITE_PID=$!

# Vite が生きていることとポートを掴んだことを確かめてからロックを解放し、URL を表示する
VITE_READY=0
for _ in $(seq 1 100); do
  if ! is_alive "$VITE_PID"; then
    echo "エラー: Vite（ポート $UI_PORT）の起動に失敗した" >&2
    exit 1
  fi
  if python3 -c '
import socket, sys
with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as c:
    sys.exit(0 if c.connect_ex(("127.0.0.1", int(sys.argv[1]))) == 0 else 1)
' "$UI_PORT"; then
    VITE_READY=1
    break
  fi
  sleep 0.1
done

if [ "$VITE_READY" -ne 1 ]; then
  echo "エラー: Vite（ポート $UI_PORT）の起動を確認できなかった" >&2
  exit 1
fi
release_port_lock

echo ""
echo "=========================================="
echo "vertfx 開発環境を起動した"
echo "  ブランチ:       ${BRANCH:-（不明）}"
echo "  作業ディレクトリ: $PWD"
GRAPH_FILE="${VERTFX_GRAPH:-$PWD/graph.json}"
echo "  保存ファイル:   ${GRAPH_FILE%.*}.patches.json"
echo "  サーバー:       http://$BACKEND_ADDR/"
echo "  Wi-Fi 擬似:     ${VERTFX_WIFI_FAKE:-なし}"
echo "  システム擬似:   ${VERTFX_SYSTEM_FAKE:-なし}"
echo "  I/F 擬似:       ${VERTFX_AUDIO_FAKE:-なし}"
echo "  ライブ試用:     ${VERTFX_LIVE_DEMO:-なし}"
echo "  開く URL:       http://${LAN_HOST}:${UI_PORT}/"
echo "  終了:           Ctrl+C"
echo "=========================================="
echo ""

set +e
wait -n "$VITE_PID" "$SERVER_PID"
STATUS=$?
set -e

if ! is_alive "$SERVER_PID"; then
  echo "エラー: vertfx serve が終了した（終了コード: $STATUS）" >&2
elif ! is_alive "$VITE_PID"; then
  echo "エラー: Vite が終了した（終了コード: $STATUS）" >&2
else
  echo "エラー: 開発サーバーのいずれかが終了した（終了コード: $STATUS）" >&2
fi
[ "$STATUS" -eq 0 ] && exit 1
exit "$STATUS"
