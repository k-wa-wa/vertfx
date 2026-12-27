{
  config,
  lib,
  pkgs,
  vertfx,
  gitCommit ? "unknown",
  ...
}:

let
  cfg = config.vertfx.ota;
in
{
  options.vertfx.ota = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "開発者モード（SSH 制御・計測設定永続化）と OTA 更新・自動ロールバックを有効にする";
    };

    gitCommit = lib.mkOption {
      type = lib.types.str;
      default = gitCommit;
      description = "現在ビルドされた Git commit ハッシュ";
    };

    substituter = lib.mkOption {
      type = lib.types.str;
      default = "https://github.com/k-wa-wa/vertfx/releases/download/cache";
      description = "OTA 更新で参照する Nix バイナリキャッシュ（Release の cache タグ）の URL";
    };

    # キャッシュの署名の公開鍵。秘密鍵は secrets/nix-cache-key.yaml（SOPS）と GitHub Secrets（NIX_CACHE_SIGNING_KEY）にある。
    # 鍵を作り直したら、ここと CI の extra-trusted-public-keys を差し替える（手順は docs/raspi.md を参照）。
    publicKey = lib.mkOption {
      type = lib.types.str;
      default = "vertfx-cache-1:V4aFBZSMBSpXe953mM8iPvgJEzxWb79flKvS+pcLUpg=";
      description = "OTA バイナリキャッシュの署名検証に使う公開鍵";
    };

    releaseApiUrl = lib.mkOption {
      type = lib.types.str;
      default = "https://api.github.com/repos/k-wa-wa/vertfx/releases/tags/cache";
      description = "チャンネル一覧を取得する GitHub Release API の URL";
    };

    bootTimeoutSecs = lib.mkOption {
      type = lib.types.ints.positive;
      default = 180;
      description = "更新後の初回起動で vertfx HTTP 応答を待つ猶予秒数";
    };

    firmwarePath = lib.mkOption {
      type = lib.types.str;
      default = "/boot/firmware";
      description = "ブートローダーが参照する FAT 区画のマウント先";
    };

    healthUrl = lib.mkOption {
      type = lib.types.str;
      default = "http://127.0.0.1:8787/api/state";
      description = "起動確認に使う vertfx サーバーの URL";
    };
  };

  config = lib.mkIf cfg.enable {
    nix.settings = {
      extra-substituters = [ cfg.substituter ];
      extra-trusted-public-keys = [ cfg.publicKey ];
      experimental-features = lib.mkDefault [
        "nix-command"
        "flakes"
      ];
    };

    environment.etc."vertfx-version.json".text = builtins.toJSON {
      commit = cfg.gitCommit;
    };

    systemd.tmpfiles.rules = [
      "d /var/lib/vertfx 0755 vertfx vertfx -"
      "d /var/lib/vertfx/ota 0755 vertfx vertfx -"
      "d /var/lib/vertfx/ssh-state 0755 vertfx vertfx -"
      "d /var/lib/vertfx/hostname-state 0755 vertfx vertfx -"
      "d /var/lib/vertfx/hostname-request 0755 vertfx vertfx -"
      "r! /var/lib/vertfx/hostname-request/request - - - - -"
      "d /var/lib/vertfx/update-request 0755 vertfx vertfx -"
      "d /var/lib/vertfx/poweroff-request 0755 vertfx vertfx -"
      "r! /var/lib/vertfx/poweroff-request/request.json - - - - -"
      "d /var/lib/vertfx-ota 0700 root root -"
      "d /run/vertfx-system 0755 root root -"
    ];

    systemd.services.vertfx = {
      path = [
        pkgs.curl
        pkgs.systemd
      ];
      environment = {
        VERTFX_STATE_DIR = "/var/lib/vertfx";
        VERTFX_VERSION_FILE = "/etc/vertfx-version.json";
        VERTFX_SYSTEM_RUN_DIR = "/run/vertfx-system";
        VERTFX_RELEASE_API_URL = cfg.releaseApiUrl;
        VERTFX_OTA_ENABLED = "1";
        VERTFX_SSH_CONTROL_ENABLED = "1";
        VERTFX_HOSTNAME_CONTROL_ENABLED = "1";
        VERTFX_POWEROFF_ENABLED = "1";
      };
    };

    # 開発者モード「SSH を許可」の保存状態を起動時・変更時に sshd.service へ同期する
    systemd.paths.vertfx-ssh-sync = {
      description = "Watch vertfx SSH developer setting";
      wantedBy = [ "multi-user.target" ];
      pathConfig = {
        PathChanged = "/var/lib/vertfx/ssh-state";
        Unit = "vertfx-ssh-sync.service";
      };
    };

    systemd.services.vertfx-ssh-sync = {
      description = "Sync sshd state from vertfx developer setting";
      wantedBy = [ "multi-user.target" ];
      after = [
        "local-fs.target"
        "systemd-tmpfiles-setup.service"
      ];
      path = [
        pkgs.systemd
        pkgs.coreutils
      ];
      environment = {
        VERTFX_STATE_DIR = "/var/lib/vertfx";
        VERTFX_SYSTEM_RUN_DIR = "/run/vertfx-system";
      };
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${vertfx}/bin/vertfx system-ssh-sync";
      };
    };

    # 起動時に avahi-daemon 等より先にカーネルホスト名を設定する（再起動を伴わず循環依存を避ける）
    systemd.services.vertfx-hostname-init = {
      description = "Apply persisted vertfx hostname before network discovery";
      wantedBy = [ "multi-user.target" ];
      after = [
        "local-fs.target"
        "systemd-tmpfiles-setup.service"
      ];
      before = [
        "avahi-daemon.service"
        "NetworkManager.service"
        "vertfx.service"
        "vertfx-tty.service"
      ];
      path = [
        pkgs.systemd
        pkgs.coreutils
      ];
      environment = {
        VERTFX_STATE_DIR = "/var/lib/vertfx";
        VERTFX_SYSTEM_RUN_DIR = "/run/vertfx-system";
      };
      serviceConfig = {
        Type = "oneshot";
        # avahi-daemon の再起動で再実行され、成功の仮状態を上書きするのを防ぐ
        RemainAfterExit = true;
        ExecStart = "${vertfx}/bin/vertfx system-hostname-sync --no-restart-avahi";
      };
    };

    systemd.services.avahi-daemon = lib.mkIf config.services.avahi.enable {
      after = [ "vertfx-hostname-init.service" ];
      wants = [ "vertfx-hostname-init.service" ];
    };

    # UI からのホスト名変更要求を検知してカーネルホスト名と avahi-daemon に反映する。
    # 処理中に届いた次の変更を落とさないよう、root 側が最初に消す要求ファイルを PathExists で監視する。
    systemd.paths.vertfx-hostname-sync = {
      description = "Watch vertfx hostname sync request";
      wantedBy = [ "multi-user.target" ];
      pathConfig = {
        PathExists = "/var/lib/vertfx/hostname-request/request";
        Unit = "vertfx-hostname-sync.service";
      };
    };

    systemd.services.vertfx-hostname-sync = {
      description = "Sync kernel hostname and avahi-daemon from vertfx setting";
      after = [
        "local-fs.target"
        "systemd-tmpfiles-setup.service"
      ];
      unitConfig = {
        # 短時間の連続変更は通し、要求ファイル削除不能などの暴走ループは止める
        StartLimitIntervalSec = 10;
        StartLimitBurst = 50;
      };
      path = [
        pkgs.systemd
        pkgs.coreutils
      ];
      environment = {
        VERTFX_STATE_DIR = "/var/lib/vertfx";
        VERTFX_SYSTEM_RUN_DIR = "/run/vertfx-system";
      };
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${vertfx}/bin/vertfx system-hostname-sync";
      };
    };

    # UI からの更新要求を受けて /boot/firmware 確認・取得・switch-to-configuration boot・再起動を行う
    systemd.paths.vertfx-update = {
      description = "Watch vertfx OTA update request";
      wantedBy = [ "multi-user.target" ];
      pathConfig = {
        PathChanged = "/var/lib/vertfx/update-request";
        Unit = "vertfx-update.service";
      };
    };

    # UI からの終了要求を受けて状態書き出し・sync・電源オフを行う
    systemd.paths.vertfx-poweroff = {
      description = "Watch vertfx poweroff request";
      wantedBy = [ "multi-user.target" ];
      pathConfig = {
        PathChanged = "/var/lib/vertfx/poweroff-request";
        Unit = "vertfx-poweroff.service";
      };
    };

    systemd.services.vertfx-poweroff = {
      description = "Power off vertfx system";
      after = [
        "local-fs.target"
        "systemd-tmpfiles-setup.service"
      ];
      path = [
        pkgs.systemd
        pkgs.coreutils
      ];
      environment = {
        VERTFX_STATE_DIR = "/var/lib/vertfx";
        VERTFX_SYSTEM_RUN_DIR = "/run/vertfx-system";
      };
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${vertfx}/bin/vertfx system-poweroff";
      };
    };

    systemd.services.vertfx-update = {
      description = "Apply vertfx NixOS OTA update";
      wants = [ "network-online.target" ];
      after = [
        "network-online.target"
        "local-fs.target"
        "systemd-tmpfiles-setup.service"
      ];
      path = [
        pkgs.nix
        pkgs.util-linux
        pkgs.systemd
        pkgs.coreutils
      ];
      environment = {
        VERTFX_SUBSTITUTER = cfg.substituter;
        VERTFX_OTA_PUBLIC_KEY = cfg.publicKey;
        VERTFX_FIRMWARE_PATH = cfg.firmwarePath;
        VERTFX_STATE_DIR = "/var/lib/vertfx";
        VERTFX_VERSION_FILE = "/etc/vertfx-version.json";
        VERTFX_OTA_PRIV_DIR = "/var/lib/vertfx-ota";
        VERTFX_SYSTEM_RUN_DIR = "/run/vertfx-system";
      };
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${vertfx}/bin/vertfx ota-apply";
      };
    };

    # 更新後の初回起動で vertfx HTTP が一定時間内に応答しなければ前の世代へ戻して再起動する
    systemd.services.vertfx-ota-boot-guard = {
      description = "Verify vertfx HTTP after OTA update or rollback";
      wantedBy = [ "multi-user.target" ];
      after = [
        "local-fs.target"
        "systemd-tmpfiles-setup.service"
      ];
      path = [
        pkgs.nix
        pkgs.util-linux
        pkgs.systemd
        pkgs.coreutils
        pkgs.curl
      ];
      environment = {
        VERTFX_BOOT_TIMEOUT_SECS = toString cfg.bootTimeoutSecs;
        VERTFX_HEALTH_URL = cfg.healthUrl;
        VERTFX_FIRMWARE_PATH = cfg.firmwarePath;
        VERTFX_STATE_DIR = "/var/lib/vertfx";
        VERTFX_OTA_PRIV_DIR = "/var/lib/vertfx-ota";
      };
      serviceConfig = {
        Type = "simple";
        ExecStart = "${vertfx}/bin/vertfx ota-boot-guard";
      };
    };
  };
}
