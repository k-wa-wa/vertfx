{
  lib,
  ...
}:

{
  imports = [
    ./wifi.nix
    ./kiosk.nix
  ];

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

  # ユーザー変更・自動ログインは無効にし、パスワード無しログイン制限の検査を明示的に許可する
  # （リリース版は root ロック、調査版は /run/vertfx/authorized_keys の動的読込のみ許可）
  users.mutableUsers = false;
  users.allowNoPasswordLogin = true;
  services.getty.autologinUser = lib.mkForce null;
}
