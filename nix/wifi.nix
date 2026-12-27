{
  lib,
  options,
  pkgs,
  vertfx,
  ...
}:

let
  # 全台共通の初期設定用 AP パスフレーズ（公開の既定値。docs/raspi.md に記載）
  apPassphrase = "vertfx-setup";
  # モデム（WWAN）・Bluetooth（DUN）を使わないため modemmanager（libqmi 等）と bluez を外した NetworkManager
  nmPackage = pkgs.networkmanager.overrideAttrs (old: {
    mesonFlags = (builtins.filter (f: !(lib.hasPrefix "-Dmodem_manager=" f)) old.mesonFlags) ++ [
      "-Dmodem_manager=false"
    ];
    buildInputs = builtins.filter (
      p: (p.pname or "") != "modemmanager" && (p.pname or "") != "bluez"
    ) old.buildInputs;
    # Release キャッシュに man 出力は無いため、system-path から man を要求させない
    meta = (old.meta or { }) // {
      outputsToInstall = [ "out" ];
    };
  });
  # ALSA プラグイン（alsa-plugins → ffmpeg、pipewire → bluez/libcamera/ffmpeg）を入れない版
  alsaUtilsNoPlugins = pkgs.alsa-utils.override {
    withPipewireLib = false;
    alsa-plugins = pkgs.runCommand "empty-alsa-plugins" { } ''
      mkdir -p $out/lib/alsa-lib
    '';
  };
in
{
  networking.hostName = "vertfx";

  # NetworkManager で Wi-Fi（クライアント / AP）と有線 LAN（eth0 DHCP）をまとめて管理する
  networking.useDHCP = false;
  # systemd の名付けだと Wi-Fi が wld0・有線が end0 になる（Pi 5 実機で確認）。
  # Wi-Fi と有線は 1 つずつなので、カーネルの名前（wlan0・eth0）をそのまま使う
  networking.usePredictableInterfaceNames = false;
  networking.networkmanager = {
    enable = true;
    package = nmPackage;
    wifi.powersave = false;
  };
  # USB モデムは使わないため modemmanager（libqmi 等）を外す
  networking.modemmanager.enable = false;

  # mDNS で <ホスト名>.local と標準の DNS-SD サービス（_http._tcp）を公開する。
  # hostName を空にしてカーネルのホスト名（vertfx-hostname-init / vertfx-hostname-sync が反映）へ追従させる。
  # 5353/udp の応答範囲は同じサブネット内だけに絞らない。
  services.avahi = {
    enable = true;
    nssmdns4 = true;
    openFirewall = true;
    extraServiceFiles = {
      vertfx = ''
        <?xml version="1.0" standalone='no'?><!--*-nxml-*-->
        <!DOCTYPE service-group SYSTEM "avahi-service.dtd">
        <service-group>
          <name replace-wildcards="yes">%h</name>
          <service>
            <type>_http._tcp</type>
            <port>8787</port>
            <txt-record>path=/</txt-record>
            <txt-record>app=vertfx</txt-record>
          </service>
        </service-group>
      '';
    };
  }
  // (
    if options.services.avahi ? settings then
      {
        settings = {
          server.host-name = "";
          publish = {
            disable-publishing = false;
            publish-addresses = true;
            publish-domain = true;
          };
        };
      }
    else
      {
        hostName = "";
        publish = {
          enable = true;
          addresses = true;
          domain = true;
        };
      }
  );

  # AP モード（ipv4.method = shared）で起動する dnsmasq だけに適用する。
  # 通常の Wi-Fi クライアント接続や有線 LAN の名前解決には一切触れない
  environment.etc."NetworkManager/dnsmasq-shared.d/captive-portal.conf".text = ''
    address=/#/192.168.4.1
  '';

  # AP 側（192.168.4.1:80）へ届いた HTTP 通信だけを vertfx（8787 番）へ転送し、
  # captive portal 判定を vertfx サーバーで受ける
  networking.nftables.enable = true;
  networking.nftables.tables."vertfx-captive" = {
    family = "ip";
    content = ''
      chain prerouting {
        type nat hook prerouting priority dstnat; policy accept;
        iifname "wlan0" ip daddr 192.168.4.1 tcp dport 80 redirect to :8787
      }
    '';
  };

  networking.firewall = {
    enable = true;
    allowedTCPPorts = [ 8787 ];
    interfaces.wlan0 = {
      allowedUDPPorts = [
        67
        53
      ];
      allowedTCPPorts = [ 53 ];
    };
  };

  # vertfx ユーザーが Web UI から Wi-Fi のスキャン・接続・設定保存・削除を行えるよう、
  # NetworkManager の Wi-Fi 操作に必要な polkit 権限だけを許可する
  security.polkit.enable = true;
  security.polkit.extraConfig = ''
    polkit.addRule(function(action, subject) {
      if (
        subject.user === "vertfx" &&
        (
          action.id === "org.freedesktop.NetworkManager.wifi.scan" ||
          action.id === "org.freedesktop.NetworkManager.network-control" ||
          action.id === "org.freedesktop.NetworkManager.settings.modify.system" ||
          action.id === "org.freedesktop.NetworkManager.settings.modify.own"
        )
      ) {
        return polkit.Result.YES;
      }
    });
  '';

  # vertfx サーバーと監視サービスが状態ファイルを共有するディレクトリ
  systemd.tmpfiles.rules = [
    "d /run/vertfx-wifi 0775 root vertfx -"
  ];

  # 800x480 の公式 7 インチ画面（40 行×100 桁）で 2 つの QR コードを縦に収め、
  # 半角ブロック文字（▀ ▄ █）を表示できるフォントを選ぶ
  console.font = "lat0-12";

  # tty2 はログインではなく QR コードと接続状態を表示する専用画面にする（Ctrl+Alt+F2 で切り替え可）
  systemd.services."getty@tty2".enable = false;
  systemd.services."autovt@tty2".enable = false;

  systemd.services.vertfx-tty = {
    description = "vertfx tty2 QR code and status display";
    wantedBy = [ "multi-user.target" ];
    after = [
      "NetworkManager.service"
      "systemd-vconsole-setup.service"
    ];
    path = [
      pkgs.bash
      pkgs.coreutils
      pkgs.gnugrep
      pkgs.gnused
      nmPackage
      pkgs.qrencode
    ];
    environment = {
      VERTFX_WIFI_IFACE = "wlan0";
      VERTFX_AP_PASSPHRASE = apPassphrase;
    };
    serviceConfig = {
      Type = "simple";
      ExecStart = "${pkgs.bash}/bin/bash ${./vertfx-tty-display.sh}";
      StandardInput = "tty";
      StandardOutput = "tty";
      StandardError = "journal";
      TTYPath = "/dev/tty2";
      TTYReset = true;
      TTYVHangup = true;
      TTYVTDisallocate = true;
      Restart = "always";
      RestartSec = "2s";
    };
  };

  # 保存済み Wi-Fi へ一定時間つながらないときに AP を出し、無接続が 2 分続いたら再探索する監視サービス
  systemd.services.vertfx-wifi-watch = {
    description = "vertfx Wi-Fi connection monitor and AP fallback";
    wantedBy = [ "multi-user.target" ];
    after = [ "NetworkManager.service" ];
    wants = [ "NetworkManager.service" ];
    path = [
      nmPackage
      pkgs.iproute2
      pkgs.iw
      pkgs.util-linux
    ];
    environment = {
      VERTFX_WIFI_IFACE = "wlan0";
      VERTFX_WIFI_RUN_DIR = "/run/vertfx-wifi";
      VERTFX_AP_PASSPHRASE = apPassphrase;
    };
    serviceConfig = {
      ExecStart = "${vertfx}/bin/vertfx wifi-watch";
      Restart = "always";
      RestartSec = "2s";
    };
  };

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
      "NetworkManager.service"
      "sound.target"
    ];
    path = [ nmPackage ];
    environment = {
      VERTFX_LISTEN = "0.0.0.0:8787";
      VERTFX_AP_PASSPHRASE = apPassphrase;
      VERTFX_GRAPH = "/var/lib/vertfx/graph.json";
      VERTFX_BUNDLED_NAMS = "${vertfx}/share/vertfx/nams/bundled";
      VERTFX_NAMS = "/var/lib/vertfx/nams";
      VERTFX_SAMPLES = "${vertfx}/share/vertfx/samples";
      VERTFX_IRS = "${vertfx}/share/vertfx/irs";
      VERTFX_WIFI_IFACE = "wlan0";
      VERTFX_WIFI_RUN_DIR = "/run/vertfx-wifi";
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
    alsaUtilsNoPlugins
    pkgs.qrencode
    pkgs.iw
  ];
  environment.pathsToLink = [ "/share/vertfx" ];
}
