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
  kioskHtml = ''
    <!doctype html>
    <html lang="ja">
      <head>
        <meta charset="utf-8" />
        <meta name="color-scheme" content="dark" />
        <title>vertfx</title>
        <style>
          *,
          *::before,
          *::after {
            box-sizing: border-box;
            cursor: none !important;
            user-select: none;
            -webkit-user-select: none;
          }
          html,
          body {
            margin: 0;
            padding: 0;
            width: 100%;
            height: 100%;
            overflow: hidden;
            background: #000000;
            color: #e8edf2;
            font-family: "Noto Sans CJK JP", sans-serif;
          }
          #app {
            position: fixed;
            inset: 0;
            width: 100%;
            height: 100%;
            border: 0;
            background: #000000;
            display: block;
          }
          #splash {
            position: fixed;
            inset: 0;
            z-index: 10;
            display: flex;
            flex-direction: column;
            align-items: center;
            justify-content: center;
            gap: 4px;
            background: #000000;
            transition: opacity 180ms ease-out;
          }
          #splash.hidden {
            opacity: 0;
            pointer-events: none;
          }
          .logo {
            width: 160px;
            height: 160px;
            display: block;
          }
          .logo svg {
            width: 100%;
            height: 100%;
            display: block;
          }
          #status {
            font-size: 22px;
            font-weight: 600;
            letter-spacing: 0.08em;
            color: #c8d3df;
            line-height: 44px;
            min-height: 44px;
            text-align: center;
          }
        </style>
      </head>
      <body>
        <iframe id="app" title="vertfx" allow="autoplay"></iframe>
        <div id="splash" data-state="booting">
          <div class="logo">${logoSvg}</div>
          <div id="status">起動中…</div>
        </div>
        <script>
          (() => {
            const UI_URL = "http://localhost:8787/?kiosk=1";
            const PROBE_URL = "http://localhost:8787/";
            const frame = document.getElementById("app");
            const splash = document.getElementById("splash");
            const statusEl = document.getElementById("status");

            const fullscreenQuery = window.matchMedia("(display-mode: fullscreen)");
            let phase = "booting";
            let appReadyOnce = false;
            let sawAppMessageInLoad = false;
            let loadAttempts = 0;
            let loadStartedAt = 0;
            let probeTimer = null;
            let loadGuardTimer = null;
            let lastLayoutLogKey = "";
            let layoutCheckTimer = null;

            function checkWindowLayout() {
              layoutCheckTimer = null;
              const sw = window.screen ? window.screen.width : 0;
              const sh = window.screen ? window.screen.height : 0;
              const iw = window.innerWidth;
              const ih = window.innerHeight;
              const ow = window.outerWidth;
              const oh = window.outerHeight;
              const isFs = fullscreenQuery.matches;
              const mismatch =
                !isFs ||
                (sw > 0 && sh > 0 && (iw !== sw || ih !== sh || ow !== sw || oh !== sh));
              const key =
                (mismatch ? "mismatch" : "ok") +
                ":" +
                iw +
                "x" +
                ih +
                "/" +
                ow +
                "x" +
                oh +
                "/" +
                sw +
                "x" +
                sh +
                "/" +
                isFs;

              if (mismatch) {
                if (key !== lastLayoutLogKey) {
                  lastLayoutLogKey = key;
                  console.error(
                    "[vertfx-kiosk] 全画面が外れている可能性を検出 " +
                      "(inner=" +
                      iw +
                      "x" +
                      ih +
                      ", outer=" +
                      ow +
                      "x" +
                      oh +
                      ", screen=" +
                      sw +
                      "x" +
                      sh +
                      ", avail=" +
                      (window.screen ? window.screen.availWidth : 0) +
                      "x" +
                      (window.screen ? window.screen.availHeight : 0) +
                      ", dpr=" +
                      window.devicePixelRatio +
                      ", displayFullscreen=" +
                      isFs +
                      ", phase=" +
                      phase +
                      ")",
                  );
                }
              } else if (lastLayoutLogKey !== "") {
                lastLayoutLogKey = "";
                console.warn(
                  "[vertfx-kiosk] 全画面へ復帰 " +
                    "(inner=" +
                    iw +
                    "x" +
                    ih +
                    ", outer=" +
                    ow +
                    "x" +
                    oh +
                    ", screen=" +
                    sw +
                    "x" +
                    sh +
                    ", phase=" +
                    phase +
                    ")",
                );
              }
            }

            function scheduleLayoutCheck(delayMs = 250) {
              if (layoutCheckTimer !== null) clearTimeout(layoutCheckTimer);
              layoutCheckTimer = setTimeout(checkWindowLayout, delayMs);
            }

            window.addEventListener("resize", () => scheduleLayoutCheck(250));
            if (typeof fullscreenQuery.addEventListener === "function") {
              fullscreenQuery.addEventListener("change", () => scheduleLayoutCheck(250));
            }
            scheduleLayoutCheck(1500);
            setInterval(checkWindowLayout, 10000);

            function setSplash(visible, text, state) {
              statusEl.textContent = text;
              splash.dataset.state = state;
              if (visible) {
                splash.classList.remove("hidden");
              } else {
                splash.classList.add("hidden");
              }
            }

            function scheduleProbe(delayMs) {
              if (probeTimer !== null) clearTimeout(probeTimer);
              probeTimer = setTimeout(probeServer, delayMs);
            }

            function resetFrameToBlank() {
              if (frame.getAttribute("src")) {
                frame.src = "about:blank";
              }
            }

            function recoverFromFailedLoad(reason) {
              if (sawAppMessageInLoad || phase === "shutting_down") return;
              clearTimeout(loadGuardTimer);
              loadGuardTimer = null;
              loadAttempts += 1;
              const elapsedMs = loadStartedAt ? Date.now() - loadStartedAt : 0;
              console.warn(
                "[vertfx-kiosk] UI の読み込みをやり直す (回数=" +
                  loadAttempts +
                  ", 経過=" +
                  elapsedMs +
                  "ms, 理由=" +
                  reason +
                  ")",
              );
              splash.dataset.retryCount = String(loadAttempts);
              splash.dataset.lastError = reason;
              resetFrameToBlank();
              const text = appReadyOnce ? "再接続中…" : "起動中…";
              phase = appReadyOnce ? "reconnecting" : "booting";
              setSplash(true, text, phase);
              scheduleProbe(Math.min(3000, 500 * loadAttempts));
            }

            function loadApp() {
              sawAppMessageInLoad = false;
              loadStartedAt = Date.now();
              phase = "loading";
              splash.dataset.state = "loading";
              if (loadGuardTimer !== null) clearTimeout(loadGuardTimer);
              const initialTimeoutMs = Math.min(30000, 10000 + loadAttempts * 5000);
              loadGuardTimer = setTimeout(
                () => recoverFromFailedLoad("start-timeout"),
                initialTimeoutMs,
              );
              frame.src = UI_URL;
            }

            async function probeServer() {
              probeTimer = null;
              if (phase !== "booting" && phase !== "reconnecting") return;
              try {
                await fetch(PROBE_URL, {
                  mode: "no-cors",
                  cache: "no-store",
                  signal: AbortSignal.timeout(1000),
                });
                loadApp();
              } catch {
                scheduleProbe(400);
              }
            }

            frame.addEventListener("load", () => {
              const currentSrc = frame.getAttribute("src") || "";
              if (!currentSrc || currentSrc === "about:blank") return;
              if (!sawAppMessageInLoad) {
                if (loadGuardTimer !== null) clearTimeout(loadGuardTimer);
                const postLoadTimeoutMs = Math.min(15000, 5000 + loadAttempts * 3000);
                loadGuardTimer = setTimeout(
                  () => recoverFromFailedLoad("no-ready-message"),
                  postLoadTimeoutMs,
                );
              }
            });

            frame.addEventListener("error", () => {
              recoverFromFailedLoad("iframe-error");
            });

            window.addEventListener("message", (event) => {
              if (event.source !== frame.contentWindow) return;
              const data = event.data;
              if (!data || data.type !== "vertfx-kiosk") return;

              sawAppMessageInLoad = true;
              loadAttempts = 0;
              if (loadGuardTimer !== null) {
                clearTimeout(loadGuardTimer);
                loadGuardTimer = null;
              }

              if (data.status === "shutting_down") {
                phase = "shutting_down";
                if (probeTimer !== null) {
                  clearTimeout(probeTimer);
                  probeTimer = null;
                }
                setSplash(true, "終了中…", "shutting_down");
              } else if (phase === "shutting_down") {
                return;
              } else if (data.status === "ready") {
                appReadyOnce = true;
                phase = "ready";
                setSplash(false, "", "ready");
              } else if (data.status === "reconnecting") {
                phase = "reconnecting";
                setSplash(true, "再接続中…", "reconnecting");
              } else if (data.status === "booting" && !appReadyOnce) {
                phase = "loading";
                setSplash(true, "起動中…", "booting");
              }
            });

            setSplash(true, "起動中…", "booting");
            probeServer();
          })();
        </script>
      </body>
    </html>
  '';

  plymouthBin = "${config.boot.plymouth.package}/bin/plymouth";
  plymouthRebootSplash = pkgs.writeShellScript "vertfx-plymouth-reboot-splash" ''
    if [ -e /run/vertfx-system/updating ]; then
      ${plymouthBin} change-mode --updates || true
      ${plymouthBin} update --status=updating || true
    fi
    exec ${plymouthBin} show-splash
  '';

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
      ExecStop = "${vertfxStopWait}";
    };
  };
}
