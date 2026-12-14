{
  lib,
  ...
}:

{
  imports = [
    ./wifi.nix
    ./kiosk.nix
    ./ota.nix
  ];

  image.baseName = lib.mkForce "vertfx-raspi5";

  system.stateVersion = "26.05";
  time.timeZone = "Asia/Tokyo";

  # 低遅延音声処理向け（PREEMPT_RT カーネルは見送り、最小限の調整を入れる）
  powerManagement.cpuFreqGovernor = "performance";
  boot.kernelParams = [
    "threadirqs"
    "irqaffinity=0-1"
    "cfg80211.ieee80211_regdom=JP"
  ];
  # 使わない ZFS を外す（Pi のカーネル向けのモジュールをビルドしないで済むようにする）
  boot.supportedFilesystems.zfs = lib.mkForce false;

  # Raspberry Pi 5 内蔵 Wi-Fi（brcmfmac）の推奨モジュールオプション
  hardware.raspberry-pi.wireless.brcmfmac-options.enable = true;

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
