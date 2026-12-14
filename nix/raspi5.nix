{
  lib,
  ...
}:

{
  imports = [ ./raspi5-common.nix ];

  image.baseName = lib.mkForce "vertfx-raspi5";

  # リリース版: root ログイン手段（パスワード・SSH・自動ログイン）を持たない
  users.users.root.hashedPassword = "!";
  services.openssh.enable = false;
}
