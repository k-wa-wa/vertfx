{
  config,
  lib,
  pkgs,
  ...
}:

let
  # web/icons/icon.svg から外周背景の矩形だけを取り除き、黒背景と一体化する透過 SVG を作る
  rawIconSvg = builtins.readFile ../web/icons/icon.svg;
  logoSvg =
    builtins.replaceStrings [ ''<rect width="512" height="512" fill="#0f1318" />'' ] [ "" ]
      rawIconSvg;

  # Plymouth テーマ（起動・更新・再起動・終了）と PNG 画像をビルド時に生成する（ランタイムに Noto フォント等を増やさない）
  vertfxPlymouthTheme =
    pkgs.runCommand "vertfx-plymouth-theme"
      {
        nativeBuildInputs = [ pkgs.librsvg ];
        passAsFile = [ "logoSvg" ];
        inherit logoSvg;
      }
      ''
        themeDir="$out/share/plymouth/themes/vertfx"
        mkdir -p "$themeDir"

        cat > fonts.conf <<EOF
        <?xml version="1.0"?>
        <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
        <fontconfig>
          <dir>${pkgs.noto-fonts-cjk-sans}/share/fonts</dir>
        </fontconfig>
        EOF

        FONTCONFIG_FILE="$PWD/fonts.conf" rsvg-convert -w 160 -h 160 "$logoSvgPath" -o "$themeDir/logo.png"

        render_msg() {
          local name="$1"
          local text="$2"
          cat > "$name.svg" <<EOF
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 360 44" width="360" height="44">
          <text x="180" y="30" text-anchor="middle" fill="#c8d3df" font-family="Noto Sans CJK JP, sans-serif" font-size="22" font-weight="600" letter-spacing="1.5">$text</text>
        </svg>
        EOF
          FONTCONFIG_FILE="$PWD/fonts.conf" rsvg-convert "$name.svg" -o "$themeDir/$name.png"
        }

        render_msg msg-boot "起動中…"
        render_msg msg-updates "更新中…"
        render_msg msg-reboot "再起動中…"
        render_msg msg-shutdown "終了中…"

        cat > "$themeDir/vertfx.plymouth" <<EOF
        [Plymouth Theme]
        Name=vertfx
        Description=vertfx boot and shutdown splash
        ModuleName=script

        [script]
        ImageDir=$themeDir
        ScriptFile=$themeDir/vertfx.script
        EOF

        cat > "$themeDir/vertfx.script" <<'EOF'
        Window.SetBackgroundTopColor(0, 0, 0);
        Window.SetBackgroundBottomColor(0, 0, 0);

        logo.image = Image("logo.png");
        logo.sprite = Sprite(logo.image);

        msg_images.boot = Image("msg-boot.png");
        msg_images.updates = Image("msg-updates.png");
        msg_images.reboot = Image("msg-reboot.png");
        msg_images.shutdown = Image("msg-shutdown.png");

        msg.sprite = Sprite(msg_images.boot);
        current_msg = msg_images.boot;
        force_updates = 0;
        current_key = "";

        fun pick_key() {
          if (force_updates) return "updates";
          mode = Plymouth.GetMode();
          if (mode == "updates" || mode == "system-upgrade" || mode == "firmware-upgrade")
            return "updates";
          if (mode == "reboot")
            return "reboot";
          if (mode == "shutdown")
            return "shutdown";
          return "boot";
        }

        fun layout() {
          key = pick_key();
          if (key != current_key) {
            current_key = key;
            if (key == "updates") current_msg = msg_images.updates;
            else if (key == "reboot") current_msg = msg_images.reboot;
            else if (key == "shutdown") current_msg = msg_images.shutdown;
            else current_msg = msg_images.boot;
            msg.sprite.SetImage(current_msg);
          }

          win_x = Window.GetX();
          win_y = Window.GetY();
          win_w = Window.GetWidth();
          win_h = Window.GetHeight();

          gap = 4;
          total_h = logo.image.GetHeight() + gap + current_msg.GetHeight();
          top_y = win_y + (win_h - total_h) / 2;

          logo.sprite.SetPosition(win_x + (win_w - logo.image.GetWidth()) / 2, top_y, 10);
          msg.sprite.SetPosition(win_x + (win_w - current_msg.GetWidth()) / 2, top_y + logo.image.GetHeight() + gap, 10);
        }

        layout();

        fun refresh_callback() {
          layout();
        }
        Plymouth.SetRefreshFunction(refresh_callback);

        fun update_status_callback(status) {
          if (status == "updating") {
            force_updates = 1;
            layout();
          }
        }
        Plymouth.SetUpdateStatusFunction(update_status_callback);

        fun display_normal_callback() {
          layout();
        }
        Plymouth.SetDisplayNormalFunction(display_normal_callback);
        EOF
      '';

  plymouthBin = "${config.boot.plymouth.package}/bin/plymouth";
  plymouthRebootSplash = pkgs.writeShellScript "vertfx-plymouth-reboot-splash" ''
    if [ -e /run/vertfx-system/updating ]; then
      ${plymouthBin} change-mode --updates || true
      ${plymouthBin} update --status=updating || true
    fi
    exec ${plymouthBin} show-splash
  '';
in
{
  # カーネルと initrd の文字・点滅カーソルを画面に出さない（VM テスト用の instrumentation 定義とは衝突しない優先度にする）
  boot.consoleLogLevel = lib.mkOverride 900 0;
  boot.kernelParams = [
    "quiet"
    "udev.log_level=3"
    "rd.udev.log_level=3"
    "systemd.show_status=false"
    "rd.systemd.show_status=false"
    "vt.global_cursor_default=0"
    "plymouth.ignore-serial-consoles"
  ];

  # 電源投入後から cage が画面を取るまで、および再起動・更新・電源断時にロゴを表示する
  boot.plymouth = {
    enable = true;
    theme = "vertfx";
    themePackages = [ vertfxPlymouthTheme ];
    logo = "${vertfxPlymouthTheme}/share/plymouth/themes/vertfx/logo.png";
  };

  # Plymouth 終了時に最後のロゴフレームを画面に残し、cage の初回描画まで黒画面の隙間を作らない
  systemd.services.plymouth-quit.serviceConfig.ExecStart = lib.mkForce [
    ""
    "${plymouthBin} quit --retain-splash"
  ];

  # 再起動・電源断時は cage が停止して DRM を解放してから Plymouth を表示する
  systemd.services.plymouth-reboot = {
    after = [ "cage-tty1.service" ];
    serviceConfig.ExecStartPost = lib.mkForce [
      ""
      "-${plymouthRebootSplash}"
    ];
  };
  systemd.services.plymouth-poweroff.after = [ "cage-tty1.service" ];
  systemd.services.plymouth-halt.after = [ "cage-tty1.service" ];
  systemd.services.plymouth-kexec.after = [ "cage-tty1.service" ];
}
