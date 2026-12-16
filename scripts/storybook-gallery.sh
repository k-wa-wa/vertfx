#!/usr/bin/env bash
# vertfx 固有の 3 画面幅を指定して tools/storybook-gallery を呼び出す薄いラッパー。
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
GALLERY_TOOL_DIR="${ROOT_DIR}/tools/storybook-gallery"
VERTFX_VIEWPORTS="mobile:スマホ:390x844,desktop:PC:1280x800,kiosk:kiosk:800x480"

usage() {
  cat <<'EOF'
Usage: scripts/storybook-gallery.sh <subcommand> [options]

Subcommands:
  capture [args...]         capture.mjs に vertfx 既定の 3 画面幅を渡して実行する
  compare [args...]         compare.mjs を実行する
  build-gallery [args...]   build-gallery.mjs を実行する
  single --storybook-dir <dir> --out-dir <dir> [--storybook-url <url>] [--title <title>] [capture args...]
                            撮影と単体ギャラリー生成をまとめて行う
  viewports                 vertfx 既定の --viewports 文字列を表示する
EOF
}

if [ "$#" -lt 1 ]; then
  usage >&2
  exit 1
fi

subcmd="$1"
shift

case "$subcmd" in
  viewports)
    printf '%s\n' "$VERTFX_VIEWPORTS"
    ;;
  capture)
    exec node "${GALLERY_TOOL_DIR}/capture.mjs" --viewports "$VERTFX_VIEWPORTS" "$@"
    ;;
  compare)
    exec node "${GALLERY_TOOL_DIR}/compare.mjs" "$@"
    ;;
  build-gallery)
    exec node "${GALLERY_TOOL_DIR}/build-gallery.mjs" "$@"
    ;;
  single)
    storybook_dir=""
    out_dir=""
    storybook_url="../storybook/"
    title="vertfx Storybook Gallery"
    extra_args=()
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --storybook-dir)
          storybook_dir="$2"
          shift 2
          ;;
        --out-dir)
          out_dir="$2"
          shift 2
          ;;
        --storybook-url)
          storybook_url="$2"
          shift 2
          ;;
        --title)
          title="$2"
          shift 2
          ;;
        *)
          extra_args+=("$1")
          shift
          ;;
      esac
    done
    if [ -z "$storybook_dir" ] || [ -z "$out_dir" ]; then
      echo "❌ single には --storybook-dir と --out-dir が必須である" >&2
      exit 1
    fi
    tmp_capture="$(mktemp -d)"
    trap 'rm -rf "$tmp_capture"' EXIT
    node "${GALLERY_TOOL_DIR}/capture.mjs" \
      --storybook-dir "$storybook_dir" \
      --out-dir "$tmp_capture" \
      --viewports "$VERTFX_VIEWPORTS" \
      "${extra_args[@]}"
    node "${GALLERY_TOOL_DIR}/build-gallery.mjs" \
      --capture-dir "$tmp_capture" \
      --out-dir "$out_dir" \
      --storybook-url "$storybook_url" \
      --title "$title"
    ;;
  -h|--help)
    usage
    ;;
  *)
    echo "❌ 未知のサブコマンド: $subcmd" >&2
    usage >&2
    exit 1
    ;;
esac
