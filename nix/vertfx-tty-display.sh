#!/usr/bin/env bash
# tty2 に現在のネットワーク状態と QR コードを表示するスクリプト。
# Linux コンソール（tty2）は日本語フォントを持たないため、表示文字は ASCII に統一する。
set -uo pipefail

IFACE="${VERTFX_WIFI_IFACE:-wlan0}"
AP_CON="${VERTFX_AP_CON:-vertfx-ap}"
AP_PASS="${VERTFX_AP_PASSPHRASE:-vertfx-setup}"
AP_IP="${VERTFX_AP_IP:-192.168.4.1}"
PORT="${VERTFX_PORT:-8787}"
DEFAULT_HOSTNAME="${VERTFX_HOSTNAME:-vertfx}"

# 現在有効なホスト名を返す。単発出力モードでは既定値（または VERTFX_HOSTNAME）を使う。
read_active_hostname() {
  local name=""
  if [ -r /proc/sys/kernel/hostname ]; then
    name=$(tr -d ' \t\r\n' < /proc/sys/kernel/hostname)
  fi
  if [ -z "$name" ]; then
    name="$DEFAULT_HOSTNAME"
  fi
  printf '%s' "$name"
}

escape_wifi_qr() {
  local s="$1"
  s="${s//\\/\\\\}"
  s="${s//;/\\;}"
  s="${s//,/\\,}"
  s="${s//:/\\:}"
  s="${s//\"/\\\"}"
  printf '%s' "$s"
}

draw_qr() {
  qrencode -t ANSIUTF8 -m 2 "$1"
}

render_ap() {
  local ssid="$1"
  local pass="$2"
  local esc_ssid esc_pass wifi_qr url
  esc_ssid=$(escape_wifi_qr "$ssid")
  esc_pass=$(escape_wifi_qr "$pass")
  wifi_qr="WIFI:T:WPA;S:${esc_ssid};P:${esc_pass};;"
  url="http://${AP_IP}:${PORT}"

  printf 'vertfx - Wi-Fi Setup Mode   SSID: %s   PASS: %s\n' "$ssid" "$pass"
  draw_qr "$wifi_qr"
  printf '1. Scan Wi-Fi QR above, then 2. Open: %s\n' "$url"
  draw_qr "$url"
}

render_connected() {
  local ssid="$1"
  local ip="$2"
  local host="${3:-$DEFAULT_HOSTNAME}"
  local url="http://${host}.local:${PORT}"

  printf 'vertfx - Wi-Fi Connected\n'
  printf '\n'
  draw_qr "$url"
  printf '\n'
  printf 'SSID: %s\n' "$ssid"
  printf 'IP:   %s\n' "${ip:-pending}"
  printf 'URL:  %s\n' "$url"
  if [ -n "$ip" ]; then
    printf '      http://%s:%s\n' "$ip" "$PORT"
  fi
}

render_searching() {
  local wired_ip="${1:-}"
  local host="${2:-$DEFAULT_HOSTNAME}"
  printf 'vertfx - Connecting to saved Wi-Fi...\n'
  printf '\n'
  if [ -n "$wired_ip" ]; then
    local url="http://${host}.local:${PORT}"
    draw_qr "$url"
    printf '\n'
    printf 'Wired LAN IP: %s\n' "$wired_ip"
    printf 'URL:          %s (or http://%s:%s)\n' "$url" "$wired_ip" "$PORT"
  else
    printf 'Searching for saved Wi-Fi networks.\n'
    printf 'Setup AP will start automatically if none connect.\n'
  fi
}

get_iface_ip() {
  local dev="$1"
  nmcli -t -f IP4.ADDRESS device show "$dev" 2>/dev/null \
    | sed -n 's/^IP4\.ADDRESS\[[0-9]*\]:\([^/]*\).*/\1/p' \
    | head -n 1
}

get_con_ssid() {
  local con="$1"
  nmcli -t -f 802-11-wireless.ssid connection show "$con" 2>/dev/null \
    | sed -n 's/^802-11-wireless\.ssid://p' \
    | head -n 1
}

read_mac_ap_ssid() {
  local addr_file="/sys/class/net/${IFACE}/address"
  if [ -r "$addr_file" ]; then
    local hex
    hex=$(tr -d ':\n ' < "$addr_file" | tr '[:lower:]' '[:upper:]')
    if [ "${#hex}" -ge 4 ]; then
      printf 'vertfx-%s' "${hex: -4}"
      return
    fi
  fi
  printf 'vertfx-0000'
}

# 単発出力モード（atelier 等での確認用）
case "${1:-}" in
  --ap)
    render_ap "${2:-vertfx-1234}" "${3:-$AP_PASS}"
    exit 0
    ;;
  --connected)
    render_connected "${2:-MyHomeWifi}" "${3:-192.168.1.50}" "${4:-$DEFAULT_HOSTNAME}"
    exit 0
    ;;
  --searching)
    render_searching "${2:-}" "${3:-$DEFAULT_HOSTNAME}"
    exit 0
    ;;
esac

# tty2 常駐表示モード: 状態が変わったときだけ再描画する
prev_key=""
while true; do
  dev_line=$(nmcli -t -f DEVICE,STATE,CONNECTION device status 2>/dev/null | grep "^${IFACE}:" | head -n 1 || true)
  dev_state=$(printf '%s' "$dev_line" | cut -d: -f2)
  dev_con=$(printf '%s' "$dev_line" | cut -d: -f3-)
  wired_ip=$(get_iface_ip "eth0" || true)
  active_host=$(read_active_hostname)

  if [ "$dev_state" = "connected" ] && [ "$dev_con" = "$AP_CON" ]; then
    ssid=$(get_con_ssid "$AP_CON")
    [ -n "$ssid" ] || ssid=$(read_mac_ap_ssid)
    key="ap|${ssid}|${AP_IP}"
    if [ "$key" != "$prev_key" ]; then
      printf '\033[2J\033[H\033[?25l'
      render_ap "$ssid" "$AP_PASS"
      prev_key="$key"
    fi
  elif [ "$dev_state" = "connected" ] && [ -n "$dev_con" ] && [ "$dev_con" != "--" ]; then
    ssid=$(get_con_ssid "$dev_con")
    [ -n "$ssid" ] || ssid="$dev_con"
    ip=$(get_iface_ip "$IFACE" || true)
    key="client|${ssid}|${ip}|${active_host}"
    if [ "$key" != "$prev_key" ]; then
      printf '\033[2J\033[H\033[?25l'
      render_connected "$ssid" "$ip" "$active_host"
      prev_key="$key"
    fi
  else
    key="search|${wired_ip}|${active_host}"
    if [ "$key" != "$prev_key" ]; then
      printf '\033[2J\033[H\033[?25l'
      render_searching "$wired_ip" "$active_host"
      prev_key="$key"
    fi
  fi

  sleep 2
done
