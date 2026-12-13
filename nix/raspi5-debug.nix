{
  lib,
  pkgs,
  ...
}:

{
  imports = [ ./raspi5-common.nix ];

  image.baseName = lib.mkForce "vertfx-raspi5-debug";

  # 調査版: root のパスワード認証は無効のままだが、OpenSSH の公開鍵認証は受け付ける。
  # "!" は OpenSSH の allowed_user() がロック済みアカウントとして公開鍵認証まで拒むため、
  # パスワード未設定かつログイン許可を表す "*" を使う
  users.users.root.hashedPassword = "*";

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
    # このサービスも止まるため、WantsMountsFor にして外れても止めない（Pi 5 の実機で確認）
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
}
