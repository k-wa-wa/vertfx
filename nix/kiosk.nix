{
  lib,
  pkgs,
  ...
}:

let
  # nixpkgs の chromium ラッパーは gtk4（→ gst-plugins-bad → flite/wildmidi 等）と
  # pipewire（→ bluez/libcamera/ffmpeg）を連れてくるため、chromium-unwrapped を直接起動する
  chromium = pkgs.chromium.browser;
  sandboxExecutableName = chromium.passthru.sandboxExecutableName;

  kioskProgram = pkgs.writeShellScript "vertfx-kiosk" ''
    set -euo pipefail

    # vertfx が 8787 で待ち受けるまで待ってから開く
    until ${pkgs.curl}/bin/curl -sf --max-time 1 http://127.0.0.1:8787/ >/dev/null; do
      sleep 0.2
    done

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
      --disable-features=Translate,OptimizationHints,MediaRouter,DialMediaRouteProvider \
      --disable-sync \
      --disable-background-networking \
      --disable-component-update \
      --check-for-update-interval=31536000 \
      --disable-pinch \
      --overscroll-history-navigation=0 \
      --touch-events=enabled \
      http://localhost:8787
  '';
in
{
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
    user = "kiosk";
    # -d: ウィンドウ枠を描画しない / -s: Ctrl+Alt+F2 等での VT 切り替えを許可する
    extraArguments = [
      "-d"
      "-s"
    ];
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
    after = [ "vertfx.service" ];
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

  # 4 コア環境での CPU とメモリの分離:
  # - 音声処理（vertfx）をコア 2・3 に専有させ、最低保証メモリを確保する
  # - OS・システム・ユーザー・キオスクはコア 0・1 に寄せる
  systemd.slices.vertfx = {
    description = "vertfx audio processing slice";
    sliceConfig = {
      AllowedCPUs = "2-3";
      MemoryMin = "512M";
    };
  };
  systemd.slices.system.sliceConfig.AllowedCPUs = "0-1";
  systemd.slices.user.sliceConfig.AllowedCPUs = "0-1";
  systemd.units."init.scope" = {
    overrideStrategy = "asDropin";
    text = ''
      [Scope]
      AllowedCPUs=0-1
    '';
  };

  systemd.services.vertfx.serviceConfig = {
    Slice = "vertfx.slice";
    MemoryMin = "512M";
    OOMScoreAdjust = -500;
  };
}
