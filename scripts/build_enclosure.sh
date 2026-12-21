#!/usr/bin/env bash
# ケースの部品どうしの重なりを調べ、印刷に出す STL を out/enclosure/ に書き出す。
# nix develop .#cad の中で実行する。
set -euo pipefail
cd "$(dirname "$0")/.."
src=hardware/enclosure
out=out/enclosure
command -v openscad >/dev/null || { echo "openscad が無い。nix develop .#cad の中で実行する" >&2; exit 1; }
mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

run() { openscad --backend=Manifold --export-format binstl "$@" 2>&1; }
export -f run

# 1 件の検査。重なりがあれば hit、無ければ clear を書く
check_one() {
  local log
  log=$(run -D "t=\"$1\"" -o "$2/$1.stl" "$3/check.scad") || true
  # 警告を先に見る。名前の打ち間違いで部品が読めないと、空の形になって「重なり無し」に見える
  if grep -qE "ERROR|WARNING" <<<"$log"; then echo "$log" >"$2/$1.result"
  elif grep -q "object is empty" <<<"$log"; then echo clear >"$2/$1.result"
  elif grep -q "Facets:" <<<"$log"; then echo hit >"$2/$1.result"
  else echo "$log" >"$2/$1.result"; fi
}
export -f check_one
mapfile -t names < <(grep -o 't == "[a-z-]*"' "$src/check.scad" | cut -d'"' -f2)
printf '%s\n' "${names[@]}" | xargs -P 4 -I{} bash -c 'check_one "$@"' _ {} "$tmp" "$src"

fail=0
for n in "${names[@]}"; do
  r=$(cat "$tmp/$n.result")
  case "$n:$r" in
    selftest:hit) echo "ok    検査そのものの確認" ;;
    known-*:hit) echo "注意  $n: 既知の重なり（README の「計測待ち」を見る）" ;;
    known-*:clear) echo "ok    $n: 重なりが解消した" ;;
    selftest:*) echo "NG    検査が重なりを見つけられていない: $r"; fail=1 ;;
    *:clear) echo "ok    $n" ;;
    *) echo "NG    $n: $r"; fail=1 ;;
  esac
done
[ "$fail" = 0 ] || exit 1

rm -f "$out"/*.stl  # 名前が変わった部品の古い STL を、誤って発注しないようにする
for p in shell floor button pwrpin clampa clampb clampc clampd usbcap; do
  log=$(run -D "part=\"$p\"" -o "$out/$p.stl" "$src/scene.scad") || { echo "$log" >&2; exit 1; }
  if grep -qE "ERROR|WARNING" <<<"$log" || ! grep -q "Status: *NoError" <<<"$log"; then echo "$p の書き出しに問題がある: $log" >&2; exit 1; fi
  echo "書き出し  $out/$p.stl"
done
