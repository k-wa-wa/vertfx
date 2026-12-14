{
  lib,
  ...
}:

{
  imports = [ ./raspi5-common.nix ];

  image.baseName = lib.mkForce "vertfx-raspi5-debug";

  # 調査版: root のパスワード認証は無効のままだが、OpenSSH の公開鍵認証は受け付ける。
  # "!" は OpenSSH の allowed_user() がロック済みアカウントとして公開鍵認証まで拒むため、
  # パスワード未設定かつログイン許可を表す "*" を使う
  users.users.root.hashedPassword = "*";
  # 秘密鍵は secrets/pi-login-key.yaml（pi_debug_ssh_key）に sops で暗号化して保管する
  users.users.root.openssh.authorizedKeys.keys = [
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIDSpp5X0GwZ8l5kdmu6yCMS8fcNmCF36sGxX1OeiYvmd vertfx-pi-debug"
  ];

  services.openssh = {
    enable = true;
    settings = {
      PasswordAuthentication = false;
      KbdInteractiveAuthentication = false;
      PermitRootLogin = "prohibit-password";
    };
  };
}
