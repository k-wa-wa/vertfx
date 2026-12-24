{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.vertfx.kiosk;

  # nixpkgs の chromium ラッパーは gtk4（→ gst-plugins-bad → flite/wildmidi 等）と
  # pipewire（→ bluez/libcamera/ffmpeg）を連れてくるため、chromium-unwrapped を直接起動する
  chromium = pkgs.chromium.browser;
  sandboxExecutableName = chromium.passthru.sandboxExecutableName;

  # web/icons/icon.svg から外周背景の矩形だけを取り除き、黒背景と一体化する透過 SVG を作る
  rawIconSvg = builtins.readFile ../web/icons/icon.svg;
  logoSvg =
    builtins.replaceStrings [ ''<rect width="512" height="512" fill="#0f1318" />'' ] [ "" ]
      rawIconSvg;

  # cage・Chromium 双方でマウスカーソルを出さないための 1x1 透明 Xcursor テーマ。
  # cage（wlroots の wlr_xcursor_manager_create(NULL, ...)）は XCURSOR_THEME を読まず
  # "default" のみを探すため、"empty" に加えて "default" テーマとしても配置する
  emptyCursorTheme =
    pkgs.runCommand "vertfx-empty-cursor"
      {
        nativeBuildInputs = [
          pkgs.librsvg
          pkgs.xcursorgen
        ];
      }
      ''
        curDir="$out/share/icons/empty/cursors"
        mkdir -p "$curDir"

        cat > "$out/share/icons/empty/index.theme" <<'EOF'
        [Icon Theme]
        Name=empty
        EOF

        printf '<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>' > transparent.svg
        rsvg-convert -w 1 -h 1 transparent.svg -o transparent.png
        echo "1 0 0 transparent.png" > cursor.cfg
        xcursorgen cursor.cfg "$curDir/default"

        for name in \
          left_ptr pointer hand hand1 hand2 text xterm ibeam \
          grab grabbing move all-scroll crosshair cross watch wait progress \
          not-allowed no-drop col-resize row-resize \
          n-resize s-resize e-resize w-resize ne-resize nw-resize se-resize sw-resize \
          ew-resize ns-resize nesw-resize nwse-resize \
          zoom-in zoom-out context-menu help cell copy alias vertical-text
        do
          ln -s default "$curDir/$name"
        done

        defaultDir="$out/share/icons/default"
        mkdir -p "$defaultDir"
        cat > "$defaultDir/index.theme" <<'EOF'
        [Icon Theme]
        Name=default
        Inherits=empty
        EOF
        ln -s ../empty/cursors "$defaultDir/cursors"
      '';

  # services.cage は PAMName = "cage"（pam_env.so）経由でシステムの XCURSOR_PATH を上書きするため、
  # 起動ラッパー側でも先頭に emptyCursorTheme を補って cage・Chromium 双方が確実に読めるようにする
  cageWithEmptyCursor =
    pkgs.runCommand "vertfx-cage"
      {
        nativeBuildInputs = [ pkgs.makeWrapper ];
      }
      ''
        mkdir -p "$out/bin"
        makeWrapper ${pkgs.cage}/bin/cage "$out/bin/cage" \
          --prefix XCURSOR_PATH : "${emptyCursorTheme}/share/icons"
      '';

  # Chromium が最初に開くローカル起動画面ページ（白フラッシュ・エラーページを抑止し、再接続中も案内を出す）
  kioskHtml = builtins.replaceStrings [ "@logoSvg@" ] [ logoSvg ] (
    builtins.readFile ./kiosk/index.html
  );

  vertfxStopWait = pkgs.writeShellScript "vertfx-stop-wait-kiosk" ''
    if [ "$(${config.systemd.package}/bin/systemctl is-system-running 2>/dev/null || true)" = "stopping" ]; then
      # 再起動・電源断時は cage-tty1 が止まってから vertfx を落とし、Plymouth の前に「再接続中…」が出るのを防ぐ
      for _ in $(${pkgs.coreutils}/bin/seq 1 60); do
        ${config.systemd.package}/bin/systemctl is-active --quiet cage-tty1.service || break
        ${pkgs.coreutils}/bin/sleep 0.05
      done
    fi
  '';

  kioskProgram = pkgs.writeShellScript "vertfx-kiosk" ''
    set -euo pipefail

    PROFILE_DIR="/var/lib/vertfx-kiosk/chromium"
    mkdir -p "$PROFILE_DIR/Default"
    touch "$PROFILE_DIR/First Run"

    # 電源断後の再起動でも復元バーを出さないよう正常終了扱いに整える
    PREFS="$PROFILE_DIR/Default/Preferences"
    if [ -f "$PREFS" ]; then
      tmp=$(mktemp)
      if ${pkgs.jq}/bin/jq '.profile.exit_type = "Normal" | .profile.exited_cleanly = true' "$PREFS" > "$tmp"; then
        mv "$tmp" "$PREFS"
      else
        rm -f "$tmp"
      fi
    fi

    if [ -x "/run/wrappers/bin/${sandboxExecutableName}" ]; then
      export CHROME_DEVEL_SANDBOX="/run/wrappers/bin/${sandboxExecutableName}"
    else
      export CHROME_DEVEL_SANDBOX="${chromium.sandbox}/bin/${sandboxExecutableName}"
    fi
    export CHROME_WRAPPER="chromium"
    export LD_LIBRARY_PATH="${
      lib.makeLibraryPath [ pkgs.wayland ]
    }''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

    if [ -n "''${LD_PRELOAD:-}" ]; then
      export LD_PRELOAD="$(echo -n "$LD_PRELOAD" | ${pkgs.coreutils}/bin/tr ':' '\n' | ${pkgs.gnugrep}/bin/grep -v '/lib/libredirect\.so$' | ${pkgs.coreutils}/bin/tr '\n' ':')"
    fi

    exec ${chromium}/libexec/chromium/chromium \
      --kiosk \
      --app=file:///etc/vertfx-kiosk/index.html \
      --ozone-platform=wayland \
      --user-data-dir="$PROFILE_DIR" \
      --no-first-run \
      --no-default-browser-check \
      --disable-search-engine-choice-screen \
      --password-store=basic \
      --use-mock-keychain \
      --disable-session-crashed-bubble \
      --hide-crash-restore-bubble \
      --disable-infobars \
      --noerrdialogs \
      --force-dark-mode \
      --enable-features=WebUIDarkMode \
      --disable-features=Translate,OptimizationHints,MediaRouter,DialMediaRouteProvider \
      --disable-sync \
      --disable-background-networking \
      --disable-component-update \
      --check-for-update-interval=31536000 \
      --disable-pinch \
      --overscroll-history-navigation=0 \
      --touch-events=enabled \
      --enable-logging=stderr \
      --log-level=0 \
      ${lib.optionalString (cfg.debugPort != null) "--remote-debugging-port=${toString cfg.debugPort}"}
  '';
in
{
  options.vertfx.kiosk = {
    debugPort = lib.mkOption {
      type = lib.types.nullOr lib.types.port;
      default = null;
      description = "VM テスト等で Chromium のリモートデバッグポートを開く場合に指定する";
    };
  };

  config = {
    environment.etc."vertfx-kiosk/index.html".text = kioskHtml;

    # Pi 5 の GPU（v3d）と Wayland（cage）に必要なグラフィックス環境を有効化する
    hardware.graphics.enable = true;

    # UI は日本語なので、キオスクの Chromium 用に CJK のフォントを入れる（既定ではフォントが 1 つも無い）。
    # iPad のヒラギノに近い見た目にするため Noto Sans CJK にする（IPAex より大きいが 62 MB 程度）
    fonts.packages = [ pkgs.noto-fonts-cjk-sans ];
    fonts.fontconfig.defaultFonts.sansSerif = [ "Noto Sans CJK JP" ];

    # キオスク表示専用の一般ユーザー
    users.users.kiosk = {
      isNormalUser = true;
      group = "kiosk";
      description = "vertfx kiosk";
      extraGroups = [
        "video"
        "render"
        "input"
      ];
    };
    users.groups.kiosk = { };

    # Wayland の cage 上で Chromium を全画面キオスク起動する
    services.cage = {
      enable = true;
      package = cageWithEmptyCursor;
      user = "kiosk";
      # -d: ウィンドウ枠を描画しない / -s: Ctrl+Alt+F2 等での VT 切り替えを許可する
      extraArguments = [
        "-d"
        "-s"
      ];
      environment = {
        XCURSOR_PATH = "${emptyCursorTheme}/share/icons";
        XCURSOR_THEME = "empty";
        XCURSOR_SIZE = "16";
      };
      program = kioskProgram;
    };

    # 初回案内・翻訳・保存・自動補完等のキオスクに不要な UI をポリシーで無効化する
    programs.chromium = {
      enable = true;
      defaultSearchProviderEnabled = false;
      extraOpts = {
        BrowserSignin = 0;
        SyncDisabled = true;
        TranslateEnabled = false;
        PasswordManagerEnabled = false;
        AutofillAddressEnabled = false;
        AutofillCreditCardEnabled = false;
        DefaultBrowserSettingEnabled = false;
        PromotionalTabsEnabled = false;
        MetricsReportingEnabled = false;
        SearchSuggestEnabled = false;
        SpellcheckEnabled = false;
        SavingBrowserHistoryDisabled = true;
        DownloadRestrictions = 3;
      };
    };

    systemd.services."cage-tty1" = {
      wants = [ "vertfx.service" ];
      serviceConfig = {
        StateDirectory = "vertfx-kiosk";
        Restart = "always";
        RestartSec = "2s";
        MemoryHigh = "1536M";
        MemoryMax = "2G";
        OOMScoreAdjust = 500;
      };
    };

    systemd.services.vertfx.serviceConfig = {
      ExecStop = "${vertfxStopWait}";
    };
  };
}
