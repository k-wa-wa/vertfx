{
  lib,
  modulesPath,
  pkgs,
  ...
}:

let
  # Pi 5 の内蔵 Wi-Fi（CYW43455 / brcmfmac43455）用のファームウェアと modprobe 設定だけを取り出す。
  # raspberrypiWirelessFirmware には他機種用や bluez-firmware も含まれるため、必要なファイルだけを残し
  # ランタイムの closure から除外する。
  pi5WifiFirmware = pkgs.runCommand "vertfx-pi5-wifi-firmware" { } ''
    mkdir -p "$out/lib/firmware/brcm" "$out/lib/firmware/cypress"
    cp -a ${pkgs.raspberrypiWirelessFirmware}/lib/firmware/brcm/brcmfmac43455-sdio* "$out/lib/firmware/brcm/"
    cp -a ${pkgs.raspberrypiWirelessFirmware}/lib/firmware/cypress/cyfmac43455-sdio* "$out/lib/firmware/cypress/"
  '';

  pi5BrcmfmacConf = pkgs.runCommand "rpi-brcmfmac.conf" { } ''
    cp ${pkgs.raspberrypiWirelessFirmware}/${pkgs.raspberrypiWirelessFirmware.brcmfmacModprobeConfig} "$out"
  '';

  # Pi 5 の GPU（v3d / vc4、kmsro は meson が自動で有効化する）だけに絞り、
  # LLVM 依存のソフトウェアレンダラー等を外す。
  # pkgs.mesa 自体は上書きせず hardware.graphics.package だけ差し替えることで、
  # chromium-unwrapped 等の再ビルドを避ける。
  mesaPi5 =
    (pkgs.mesa.override {
      galliumDrivers = [
        "v3d"
        "vc4"
      ];
      vulkanDrivers = [ ];
      vulkanLayers = [ ];
    }).overrideAttrs
      (old: {
        outputs = [ "out" ];
        separateDebugInfo = false;
        mesonFlags =
          (builtins.filter (
            f:
            !(lib.hasPrefix "-Dgallium-rusticl=" f)
            && !(lib.hasPrefix "-Dtools=" f)
            && !(lib.hasPrefix "-Dinstall-mesa-clc=" f)
            && !(lib.hasPrefix "-Dinstall-precomp-compiler=" f)
          ) old.mesonFlags)
          ++ [
            (lib.mesonEnable "llvm" false)
            (lib.mesonEnable "gallium-va" false)
            (lib.mesonBool "gallium-rusticl" false)
            (lib.mesonOption "tools" "")
            (lib.mesonBool "install-mesa-clc" false)
            (lib.mesonBool "install-precomp-compiler" false)
          ];
        postInstall = "";
        postFixup = builtins.replaceStrings [ "$opencl/lib/libRusticlOpenCL.so" ] [ "" ] old.postFixup;
      });
  # OS と同じ nixpkgs（nixos-raspberrypi 側）で vertfx をビルドし、glibc 等の二重持ちを防ぐ
  vertfx = pkgs.callPackage ./package.nix { };
in
{
  # sd-image-raspberrypi.nix が読む profiles/base.nix はインストール CD 用のツール（vim 等）と
  # 多数のファイルシステムを入れるため無効化する
  disabledModules = [ "${modulesPath}/profiles/base.nix" ];

  imports = [
    ./wifi.nix
    ./plymouth.nix
    ./kiosk.nix
    ./realtime.nix
    ./ota.nix
  ];

  _module.args.vertfx = vertfx;

  image.baseName = lib.mkForce "vertfx-raspi5";

  system.stateVersion = "26.05";
  time.timeZone = "Asia/Tokyo";

  # Pi 5 ファームウェアの虹色スプラッシュを抑止する
  hardware.raspberry-pi.config.all.options.disable_splash = {
    enable = true;
    value = true;
  };

  # initrd 段階から Freenove 4.3 インチ DSI（公式 7 インチ互換: vc4-kms-dsi-7inch / tc358762）へ
  # Plymouth を出力できるよう KMS・DSI 関連モジュールを含める（allowMissing = true 前提）。
  # vc4・panel-simple・dw-mipi-dsi・pcie_brcmstb・i2c_brcmstb は nixos-raspberrypi 側で既に入り、
  # v3d は 3D 描画専用で KMS 表示には不要なため入れない。
  boot.initrd.availableKernelModules = [
    "rp1"
    "drm-rp1-dsi"
    "i2c-designware-platform"
    "tc358762"
    "panel-raspberrypi-touchscreen"
    "rpi-panel-attiny-regulator"
  ];

  # 低遅延音声処理向け（threadirqs・irqaffinity・nohz_full・rcu_nocbs は nix/realtime.nix に集約）
  powerManagement.cpuFreqGovernor = "performance";
  boot.kernelParams = [
    "cfg80211.ieee80211_regdom=JP"
  ];

  # 起動・更新に必要なファイルシステム（vfat・ext4）だけを有効にする
  boot.supportedFilesystems = lib.mkForce {
    vfat = true;
    ext4 = true;
  };

  # linux-firmware 全体や Bluetooth ファームウェアを入れず、Pi 5 Wi-Fi と規制 DB だけを入れる
  hardware.enableRedistributableFirmware = lib.mkForce false;
  hardware.wirelessRegulatoryDatabase = true;
  hardware.firmware = [ pi5WifiFirmware ];

  # Raspberry Pi 5 内蔵 Wi-Fi（brcmfmac）の推奨モジュールオプション（1 ファイルだけ切り出して参照）
  hardware.raspberry-pi.wireless.brcmfmac-options.enable = true;
  environment.etc."modprobe.d/rpi-brcmfmac.conf".source = lib.mkForce pi5BrcmfmacConf;

  # Bluetooth は使わないため OS 側・Device Tree 側とも無効化する
  hardware.bluetooth.enable = false;
  hardware.raspberry-pi.config.all.dt-overlays.disable-bt.enable = true;

  # Pi 5 GPU 専用の最小 Mesa（LLVM なし）
  hardware.graphics.package = mesaPi5;

  # 端末からの更新は nix-store --realise / nix-env / switch-to-configuration で行うため、
  # nixpkgs ソースを closure に引き込む flake registry・NIX_PATH・channel は入れない
  nixpkgs.flake.setFlakeRegistry = false;
  nixpkgs.flake.setNixPath = false;
  nix.channel.enable = false;

  # マニュアル・info・文書・インストーラー道具・既定の perl/rsync/strace・importd（gnupg）を外す
  documentation = {
    enable = false;
    man.enable = false;
    info.enable = false;
    doc.enable = false;
    nixos.enable = false;
  };
  environment.defaultPackages = [ ];
  system.disableInstallerTools = true;
  systemd.package =
    (pkgs.systemd.override {
      withImportd = false;
      withSysupdate = false;
    }).overrideAttrs
      (old: {
        # Release キャッシュに man 出力は無いため、system-path / udev-path から man を要求させない
        meta = (old.meta or { }) // {
          outputsToInstall = [ "out" ];
        };
      });

  # /dev/vcio は全ファームウェアタグを受け付けるため常駐の vertfx ユーザーには渡さず、
  # root の timer が get_throttled の値だけを /run/vertfx-system/throttled へ書き出す。
  systemd.services.vertfx-throttled-sync = {
    description = "Write Raspberry Pi throttled flag for vertfx";
    unitConfig = {
      ConditionPathExists = "/dev/vcio";
      # 定期起動が既定の上限（10 秒に 5 回）に掛かって止まらないようにする
      StartLimitIntervalSec = 0;
    };
    serviceConfig = {
      Type = "oneshot";
      # 起動・終了の通知を SD カードのジャーナルに溜めない（失敗の警告は残る）
      LogLevelMax = "notice";
      ExecStart = "${vertfx}/bin/vertfx system-throttled-sync";
      Environment = "VERTFX_SYSTEM_RUN_DIR=/run/vertfx-system";
    };
  };
  systemd.timers.vertfx-throttled-sync = {
    wantedBy = [ "timers.target" ];
    timerConfig = {
      OnBootSec = "2s";
      OnUnitActiveSec = "5s";
      AccuracySec = "500ms";
    };
  };

  # パスワードログイン・自動ログインは無効にし、OpenSSH の公開鍵認証だけを設定する。
  # "!" は OpenSSH の allowed_user() がロック済みアカウントとして公開鍵認証まで拒むため "*" を使う。
  users.mutableUsers = false;
  users.allowNoPasswordLogin = true;
  services.getty.autologinUser = lib.mkForce null;
  users.users.root.hashedPassword = "*";
  # 秘密鍵は secrets/pi-login-key.yaml（pi_debug_ssh_key）に sops で暗号化して保管する
  users.users.root.openssh.authorizedKeys.keys = [
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDSpp5X0GwZ8l5kdmu6yCMS8fcNmCF36sGxX1OeiYvmd vertfx-pi-debug"
  ];

  # OpenSSH は組み込んでおくが普段は止めておき、設定画面の開発者モード「SSH を許可」から起動・停止する
  services.openssh = {
    enable = true;
    settings = {
      PasswordAuthentication = false;
      KbdInteractiveAuthentication = false;
      PermitRootLogin = "prohibit-password";
    };
  };
  systemd.services.sshd.wantedBy = lib.mkForce [ ];
}
