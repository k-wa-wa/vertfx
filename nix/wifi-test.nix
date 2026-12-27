{
  pkgs,
  vertfx,
}:

let
  # リポジトリに平文の秘密鍵を残さず authorizedKeys の経路を確かめるため、ビルド時にテスト専用鍵を作る
  testSshKey =
    pkgs.runCommand "vertfx-wifi-test-ssh-key"
      {
        nativeBuildInputs = [ pkgs.openssh ];
      }
      ''
        mkdir -p $out
        ssh-keygen -q -t ed25519 -N "" -C vertfx-wifi-test -f $out/id_ed25519
      '';
in
pkgs.testers.runNixOSTest {
  name = "vertfx-wifi";

  nodes.pi =
    { lib, ... }:
    {
      imports = [ ./wifi.nix ];

      _module.args = {
        inherit vertfx;
      };

      # 仮想無線（mac80211_hwsim）で wlan0（Pi 側）と wlan1（対向の端末・家庭用 AP 側）を作る
      boot.kernelModules = [ "mac80211_hwsim" ];
      boot.extraModprobeConfig = "options mac80211_hwsim radios=2";

      # qemu-vm.nix が VM 内で mkVMOverride (優先度 10) で無効にするため、優先度 5 で上書きする
      networking.wireless.enable = lib.mkOverride 5 true;

      # 対向側の wlan1 は NetworkManager に触らせず、テスト用 netns へ移す
      networking.networkmanager.unmanaged = [ "interface-name:wlan1" ];

      # 調査版と同じ SSH 鍵認証設定（hashedPassword = "*" + authorizedKeys で公開鍵ログインが通ることも合わせて確かめる）
      users.mutableUsers = false;
      users.allowNoPasswordLogin = true;
      users.users.root.hashedPasswordFile = lib.mkForce null;
      users.users.root.hashedPassword = "*";
      users.users.root.openssh.authorizedKeys.keyFiles = [ "${testSshKey}/id_ed25519.pub" ];
      services.openssh = {
        enable = true;
        settings = {
          PasswordAuthentication = false;
          KbdInteractiveAuthentication = false;
          PermitRootLogin = "prohibit-password";
        };
      };

      # AP 無通信での再探索ループとゲートウェイ疎通監視もテスト内で検証できるように短縮する（接続待ちは本番どおり 30 秒）
      systemd.services.vertfx-wifi-watch.environment = {
        VERTFX_WIFI_AP_IDLE_SECS = "15";
        VERTFX_WIFI_GW_PROBE_SECS = "5";
      };

      environment.systemPackages = with pkgs; [
        curl
        dhcpcd
        dnsmasq
        dnsutils
        hostapd
        iproute2
        iw
        jq
        openssh
        wpa_supplicant
      ];
    };

  testScript = ''
    import json
    from datetime import timedelta

    pi.start()
    pi.wait_for_unit("NetworkManager.service")
    pi.wait_for_unit("vertfx.service")
    pi.wait_for_unit("vertfx-wifi-watch.service")
    pi.wait_for_unit("vertfx-tty.service")
    pi.wait_for_unit("avahi-daemon.service")
    pi.wait_for_unit("sshd.service")
    pi.wait_for_open_port(8787)

    # 対向側ラジオ（wlan1）を専用 netns へ移す
    pi.succeed("ip netns add sim")
    phy1 = pi.succeed("cat /sys/class/net/wlan1/phy80211/name").strip()
    pi.succeed(f"iw phy {phy1} set netns name sim")
    pi.succeed("ip netns exec sim ip link set lo up")
    pi.succeed("ip netns exec sim ip link set wlan1 up")

    # 1. 保存済み Wi-Fi が無いため、約 30 秒後に AP モードへ移行することを確かめる
    mac = pi.succeed("cat /sys/class/net/wlan0/address").strip().replace(":", "").upper()
    expected_ssid = f"vertfx-{mac[-4:]}"

    pi.wait_until_succeeds(
        "nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:vertfx-ap$'",
        timeout=60,
    )
    ap_ssid = pi.succeed("nmcli -g 802-11-wireless.ssid connection show vertfx-ap").strip()
    assert ap_ssid == expected_ssid, f"expected {expected_ssid}, got {ap_ssid}"
    ap_psk = pi.succeed("nmcli -s -g 802-11-wireless-security.psk connection show vertfx-ap").strip()
    assert ap_psk == "vertfx-setup", f"unexpected psk: {ap_psk}"

    # 2. 対向端末（wlan1）から AP へ接続し、DHCP・captive portal DNS・HTTP 302・Web UI API を確かめる
    pi.succeed(
        "cat > /tmp/client-ap.conf <<EOF\n"
        "network={\n"
        f'  ssid="{expected_ssid}"\n'
        '  psk="vertfx-setup"\n'
        "}\n"
        "EOF"
    )
    pi.succeed("ip netns exec sim wpa_supplicant -B -i wlan1 -c /tmp/client-ap.conf -P /run/sim-wpa.pid")
    pi.wait_until_succeeds("ip netns exec sim iw dev wlan1 link | grep -q 'Connected'", timeout=30)
    pi.succeed("ip netns exec sim dhcpcd -4 -1 wlan1")
    pi.wait_until_succeeds("ip netns exec sim ip -4 addr show wlan1 | grep -q '192.168.4.'", timeout=20)

    # DNS が 192.168.4.1 を返すこと（AP 時のみ）
    dns_ans = pi.succeed("ip netns exec sim dig +short @192.168.4.1 captive.apple.com").strip()
    assert dns_ans == "192.168.4.1", f"unexpected dns answer: {dns_ans}"

    # 80 番への captive portal 判定が 302 で 192.168.4.1:8787/?wifi=1 へ飛ぶこと
    headers = pi.succeed(
        f"ip netns exec sim curl -sS -D - -o /dev/null --resolve captive.apple.com:80:{dns_ans} http://captive.apple.com/hotspot-detect.html"
    )
    assert "302 Found" in headers, f"expected 302, got:\n{headers}"
    assert "http://192.168.4.1:8787/?wifi=1" in headers, f"missing redirect location:\n{headers}"

    wifi_json = json.loads(pi.succeed("ip netns exec sim curl -fsS http://192.168.4.1:8787/api/wifi"))
    assert wifi_json["available"] is True, wifi_json
    assert wifi_json["mode"] == "ap", wifi_json
    assert wifi_json["ap_ssid"] == expected_ssid, (wifi_json, expected_ssid)
    assert wifi_json["ip"] == "192.168.4.1", wifi_json

    # 3. 対向を模擬家庭用 AP（HomeWiFi）に切り替え、Web UI API（vertfx ユーザー + polkit）から接続する
    pi.succeed("ip netns exec sim dhcpcd -k wlan1 || true")
    pi.succeed("pkill -F /run/sim-wpa.pid || true")
    pi.wait_until_succeeds("[ \"$(iw dev wlan0 station dump | grep -c '^Station ')\" -eq 0 ]", timeout=20)

    pi.succeed("ip netns exec sim ip addr flush dev wlan1")
    pi.succeed("ip netns exec sim ip addr add 10.42.0.1/24 dev wlan1")
    pi.succeed(
        "cat > /tmp/home-ap.conf <<'EOF'\n"
        "interface=wlan1\n"
        "driver=nl80211\n"
        "ssid=HomeWiFi\n"
        "hw_mode=g\n"
        "channel=6\n"
        "wpa=2\n"
        "wpa_passphrase=homepassword123\n"
        "wpa_key_mgmt=WPA-PSK\n"
        "rsn_pairwise=CCMP\n"
        "EOF"
    )
    pi.succeed("ip netns exec sim hostapd -B -P /run/sim-hostapd.pid /tmp/home-ap.conf")
    pi.succeed(
        "ip netns exec sim dnsmasq --interface=wlan1 --bind-interfaces "
        "--dhcp-range=10.42.0.50,10.42.0.100,255.255.255.0,1h --pid-file=/run/sim-dnsmasq.pid"
    )

    # vertfx ユーザー（polkit 経由）で保存・接続を実行する
    res = json.loads(
        pi.succeed(
            "curl -fsS -X POST -H 'Content-Type: application/json' "
            "-d '{\"ssid\":\"HomeWiFi\",\"password\":\"homepassword123\",\"hidden\":false}' "
            "http://127.0.0.1:8787/api/wifi/connect"
        )
    )
    assert res["ok"] is True and res["switching"] is True

    pi.wait_until_succeeds(
        "nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:' && "
        "! nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:vertfx-ap$'",
        timeout=40,
    )
    client_state = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/wifi"))
    assert client_state["mode"] == "client", client_state
    assert client_state["active_ssid"] == "HomeWiFi", client_state
    assert client_state["ip"].startswith("10.42.0."), client_state
    assert any(s["ssid"] == "HomeWiFi" for s in client_state["saved"]), client_state

    # mDNS（vertfx.local）が名前解決できることと、標準 DNS-SD（_http._tcp）が出ていること
    pi.wait_until_succeeds("avahi-resolve -n vertfx.local | grep -q '10.42.0.'", timeout=20)
    pi.wait_until_succeeds(
        "avahi-browse -rpt _http._tcp | grep -q 'app=vertfx'",
        timeout=20,
    )

    # 3b. HomeWiFi を一度止めると 30 秒後に AP へ戻り、無通信 15 秒で再探索して復帰した HomeWiFi に再接続すること
    pi.succeed("pkill -F /run/sim-hostapd.pid")
    pi.wait_until_succeeds(
        "nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:vertfx-ap$'",
        timeout=80,
    )
    pi.succeed("ip netns exec sim hostapd -B -P /run/sim-hostapd.pid /tmp/home-ap.conf")
    pi.wait_until_succeeds(
        "nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:' && "
        "! nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:vertfx-ap$'",
        timeout=60,
    )

    # 手動 AP は無接続のままタイムアウトを超えても維持する。
    pi.succeed("curl -fsS -X POST http://127.0.0.1:8787/api/wifi/ap")
    pi.wait_until_succeeds(
        "curl -fsS http://127.0.0.1:8787/api/wifi | jq -e '.mode == \"ap\" and .ap_passphrase != null'",
        timeout=45,
    )
    pi.sleep(duration=timedelta(seconds=20))
    pi.succeed("nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:vertfx-ap$'")

    # 空パスワードでも元の UUID と認証情報で接続でき、手動指定が消える。
    pi.succeed(
        "curl -fsS -X POST -H 'Content-Type: application/json' "
        "-d '{\"ssid\":\"HomeWiFi\",\"password\":\"\"}' http://127.0.0.1:8787/api/wifi/connect"
    )
    pi.wait_until_succeeds("test ! -f /run/vertfx-wifi/manual-ap", timeout=40)
    restored = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/wifi"))
    assert restored["active_ssid"] == "HomeWiFi" and restored["ap_passphrase"] is None
    assert restored["saved"][0]["uuid"] == client_state["saved"][0]["uuid"]

    # 手動指定を解除すると、端末の接続待ちをせず保存済み Wi-Fi を再探索する。
    pi.succeed("curl -fsS -X POST http://127.0.0.1:8787/api/wifi/ap")
    pi.wait_until_succeeds(
        "curl -fsS http://127.0.0.1:8787/api/wifi | jq -e '.mode == \"ap\" and .manual_ap'",
        timeout=45,
    )
    pi.succeed("curl -fsS -X DELETE http://127.0.0.1:8787/api/wifi/ap")
    pi.wait_until_succeeds(
        "curl -fsS http://127.0.0.1:8787/api/wifi | "
        "jq -e '.mode == \"client\" and .active_ssid == \"HomeWiFi\" and .manual_ap == false'",
        timeout=40,
    )

    # 3c. リンクが接続中のままゲートウェイが ARP に答えなくなった場合、1 回では切らず 3 回連続失敗でつなぎ直し、復帰を検知すること
    pi.succeed("ip netns exec sim ip addr del 10.42.0.1/24 dev wlan1")
    pi.succeed("ip neigh del 10.42.0.1 dev wlan0 || true")
    pi.wait_until_succeeds(
        "journalctl -u vertfx-wifi-watch --no-pager | grep -q 'ゲートウェイへの疎通に失敗した（1/3）'",
        timeout=40,
    )
    pi.fail("journalctl -u vertfx-wifi-watch --no-pager | grep -q 'つなぎ直す'")
    pi.wait_until_succeeds(
        "journalctl -u vertfx-wifi-watch --no-pager | grep -q 'つなぎ直す（1 回目'",
        timeout=60,
    )
    pi.succeed("ip netns exec sim ip addr add 10.42.0.1/24 dev wlan1")
    pi.wait_until_succeeds(
        "nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:' && "
        "! nmcli -t -f DEVICE,STATE,CONNECTION device status | grep -q '^wlan0:connected:vertfx-ap$'",
        timeout=60,
    )
    pi.wait_until_succeeds(
        "journalctl -u vertfx-wifi-watch --no-pager | grep -q 'ゲートウェイへの疎通が復旧した'",
        timeout=40,
    )

    # 4. 調査版の OpenSSH 設定（hashedPassword = "*" + authorizedKeys）で鍵認証が通り、パスワード無し拒否になること
    pi.succeed("install -m 0600 ${testSshKey}/id_ed25519 /tmp/test_key")
    pi.succeed("ssh -i /tmp/test_key -o StrictHostKeyChecking=no -o PasswordAuthentication=no root@127.0.0.1 true")
    pi.fail("ssh -o StrictHostKeyChecking=no -o PubkeyAuthentication=no -o BatchMode=yes root@127.0.0.1 true")

    # 5. tty2 QR 表示スクリプトが AP / 接続中どちらも出力できること
    ap_screen = pi.succeed("bash ${./vertfx-tty-display.sh} --ap vertfx-1234 vertfx-setup")
    assert "vertfx-1234" in ap_screen and "vertfx-setup" in ap_screen and "192.168.4.1:8787" in ap_screen
    conn_screen = pi.succeed("bash ${./vertfx-tty-display.sh} --connected HomeWiFi 10.42.0.50")
    assert "HomeWiFi" in conn_screen and "vertfx.local:8787" in conn_screen
    custom_screen = pi.succeed("bash ${./vertfx-tty-display.sh} --connected HomeWiFi 10.42.0.50 vertfx-1")
    assert "HomeWiFi" in custom_screen and "vertfx-1.local:8787" in custom_screen
  '';
}
