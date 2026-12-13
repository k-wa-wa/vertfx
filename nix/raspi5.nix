{
  config,
  lib,
  pkgs,
  vertfx,
  ...
}:

{
  system.stateVersion = "26.05";
  image.baseName = lib.mkForce "vertfx-raspi5";

  networking.hostName = "vertfx";
  time.timeZone = "Asia/Tokyo";

  # 低遅延音声処理向け（PREEMPT_RT カーネルは見送り、最小限の調整を入れる）
  powerManagement.cpuFreqGovernor = "performance";
  boot.kernelParams = [ "threadirqs" ];
  # 使わない ZFS を外す（Pi のカーネル向けのモジュールをビルドしないで済むようにする）
  boot.supportedFilesystems.zfs = lib.mkForce false;

  # Raspberry Pi 5 内蔵 Wi-Fi（brcmfmac）の推奨モジュールオプション
  hardware.raspberry-pi.wireless.brcmfmac-options.enable = true;

  # ネットワーク: AP（wlan0）を 192.168.4.1/24 固定＋DHCP、有線 LAN は DHCP クライアント
  networking.useDHCP = false;
  # systemd の名付けだと Wi-Fi が wld0・有線が end0 になり、wlan0 を名指しする hostapd が起動しない
  # （Pi 5 の実機で確認）。Wi-Fi と有線は 1 つずつなので、カーネルの名前（wlan0・eth0）をそのまま使う
  networking.usePredictableInterfaceNames = false;
  networking.useNetworkd = true;
  networking.wireless.enable = false;
  systemd.network.enable = true;
  systemd.network.wait-online.enable = false;

  systemd.network.networks."10-wlan0" = {
    matchConfig.Name = "wlan0";
    address = [ "192.168.4.1/24" ];
    networkConfig = {
      DHCPServer = true;
      ConfigureWithoutCarrier = true;
    };
    dhcpServerConfig = {
      PoolOffset = 10;
      PoolSize = 200;
      EmitDNS = false;
      EmitRouter = false;
    };
    linkConfig.RequiredForOnline = "no";
  };

  systemd.network.networks."20-wired" = {
    matchConfig.Name = "en* eth*";
    networkConfig = {
      DHCP = "yes";
    };
    linkConfig.RequiredForOnline = "no";
  };

  # FAT 区画（/boot/firmware）に置いたパスフレーズを読んでから hostapd を起動する
  # ファイルが無い・短すぎる（WPA2 は 8 文字以上）ときは黙って既定値にせず失敗させる
  systemd.services.vertfx-wifi-config = {
    description = "Load vertfx Wi-Fi AP passphrase from /boot/firmware";
    wantedBy = [ "multi-user.target" ];
    before = [ "hostapd.service" ];
    # /boot/firmware は使われないと 1 分で外れる automount である。Requires にすると外れたときに
    # このサービスも止まり、hostapd まで止まる（Pi 5 の実機で確認）。Wants にして外れても止めない
    unitConfig.WantsMountsFor = "/boot/firmware";
    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
    };
    path = [
      pkgs.coreutils
      pkgs.util-linux
    ];
    script = ''
      set -euo pipefail
      export LC_ALL=C
      PW_SRC="/boot/firmware/vertfx-wifi-password.txt"
      PW_DST="/run/vertfx/wifi-passphrase"

      if [ ! -f "$PW_SRC" ]; then
        echo "エラー: Wi-Fi パスフレーズファイル $PW_SRC が無い。SD カードの FIRMWARE 区画に 8〜63 文字のパスフレーズを書いた vertfx-wifi-password.txt を置いて再起動すること。AP は起動しない。" >&2
        rm -f "$PW_DST"
        exit 1
      fi

      PW=$(tr -d '\r' < "$PW_SRC")
      while [[ "$PW" == *$'\n' ]]; do
        PW="''${PW%$'\n'}"
      done
      if [[ "$PW" == *$'\n'* ]]; then
        echo "エラー: $PW_SRC に複数行が書かれている。1 行のパスフレーズだけを書くこと。AP は起動しない。" >&2
        rm -f "$PW_DST"
        exit 1
      fi

      LEN=''${#PW}
      if [ "$LEN" -lt 8 ] || [ "$LEN" -gt 63 ]; then
        echo "エラー: $PW_SRC のパスフレーズ長が $LEN 文字である（WPA2 は 8〜63 文字が必要）。AP を起動しない。" >&2
        rm -f "$PW_DST"
        exit 1
      fi

      install -d -m 0755 /run/vertfx
      umask 077
      printf '%s\n' "$PW" > "$PW_DST"
      chmod 0600 "$PW_DST"
      rfkill unblock wifi || true
    '';
  };

  services.hostapd = {
    enable = true;
    radios.wlan0 = {
      band = "2g";
      channel = 6;
      countryCode = "JP";
      wifi4 = {
        enable = true;
        capabilities = [ "SHORT-GI-20" ];
      };
      wifi5.enable = false;
      networks.wlan0 = {
        ssid = "vertfx";
        authentication = {
          mode = "wpa2-sha1";
          wpaPasswordFile = "/run/vertfx/wifi-passphrase";
        };
      };
    };
  };

  systemd.services.hostapd = {
    requires = [ "vertfx-wifi-config.service" ];
    after = [ "vertfx-wifi-config.service" ];
  };

  # AP 側は 8787/tcp と DHCP（67/udp）を開く（OpenSSH は openFirewall の既定により 22/tcp を開ける）
  networking.firewall = {
    enable = true;
    interfaces.wlan0 = {
      allowedTCPPorts = [ 8787 ];
      allowedUDPPorts = [ 67 ];
    };
  };

  # 調査用 SSH（鍵認証のみ、公開鍵は FAT 区画の vertfx-authorized_keys から読む）
  services.openssh = {
    enable = true;
    settings = {
      PasswordAuthentication = false;
      KbdInteractiveAuthentication = false;
      PermitRootLogin = "prohibit-password";
    };
    authorizedKeysFiles = [ "/run/vertfx/authorized_keys" ];
  };

  systemd.services.vertfx-ssh-keys = {
    description = "Load SSH authorized_keys from /boot/firmware";
    wantedBy = [ "multi-user.target" ];
    before = [ "sshd.service" ];
    # /boot/firmware は使われないと 1 分で外れる automount である。Requires にすると外れたときに
    # このサービスも止まり、hostapd まで止まる（Pi 5 の実機で確認）。Wants にして外れても止めない
    unitConfig.WantsMountsFor = "/boot/firmware";
    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
    };
    path = [ pkgs.coreutils ];
    script = ''
      set -euo pipefail
      KEY_SRC="/boot/firmware/vertfx-authorized_keys"
      KEY_DST="/run/vertfx/authorized_keys"

      if [ ! -f "$KEY_SRC" ] || [ ! -s "$KEY_SRC" ]; then
        echo "警告: SSH 公開鍵ファイル $KEY_SRC が見つからないか空である。SSH でログインするには SD カードの FIRMWARE 区画に公開鍵を置くこと。" >&2
        rm -f "$KEY_DST"
        exit 0
      fi

      install -d -m 0755 /run/vertfx
      tr -d '\r' < "$KEY_SRC" > "$KEY_DST"
      chmod 0600 "$KEY_DST"
    '';
  };

  # 調査用の一時措置: 画面（HDMI とキーボード）で root に自動でログインする
  # Pi に触れる人なら誰でも root になれるので、Wi-Fi の問題が片付いたら外す
  services.getty.autologinUser = "root";

  # vertfx サービス（専用ユーザー・audio グループ・リアルタイム優先度の上限付与）
  users.users.vertfx = {
    isSystemUser = true;
    group = "vertfx";
    extraGroups = [ "audio" ];
  };
  users.groups.vertfx = { };

  systemd.services.vertfx = {
    description = "vertfx guitar processor";
    wantedBy = [ "multi-user.target" ];
    after = [
      "network.target"
      "sound.target"
    ];
    environment = {
      VERTFX_LISTEN = "0.0.0.0:8787";
      VERTFX_GRAPH = "/var/lib/vertfx/graph.json";
      VERTFX_NAMS = "/var/lib/vertfx/nams";
      VERTFX_SAMPLES = "${vertfx}/share/vertfx/samples";
      VERTFX_IRS = "${vertfx}/share/vertfx/irs";
    };
    serviceConfig = {
      User = "vertfx";
      Group = "vertfx";
      StateDirectory = "vertfx";
      WorkingDirectory = "/var/lib/vertfx";
      ExecStartPre = "${pkgs.coreutils}/bin/mkdir -p /var/lib/vertfx/nams";
      ExecStart = "${vertfx}/bin/vertfx serve";
      Restart = "always";
      RestartSec = "2s";
      LimitRTPRIO = 95;
      LimitMEMLOCK = "infinity";
    };
  };

  environment.systemPackages = [
    vertfx
    pkgs.alsa-utils
  ];
  environment.pathsToLink = [ "/share/vertfx" ];
}
