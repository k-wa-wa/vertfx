{
  pkgs,
  vertfx,
}:

pkgs.testers.runNixOSTest {
  name = "vertfx-kiosk";

  nodes.pi =
    { config, lib, ... }:
    {
      imports = [
        ./wifi.nix
        ./plymouth.nix
        ./kiosk.nix
        ./realtime.nix
      ];

      _module.args = {
        inherit vertfx;
      };

      # Pi 5 実機と同じユーザー・コア・GPU 前提に合わせる
      users.mutableUsers = false;
      users.allowNoPasswordLogin = true;
      services.getty.autologinUser = lib.mkForce null;

      # テスト中だけ Chromium の CDP ポートを開き、起動画面と再接続画面の DOM を直接確かめる
      vertfx.kiosk.debugPort = 9222;
      environment.systemPackages = [ pkgs.python3 ];

      # 再起動後の journalctl -b -1 で終了順を検証できるよう journald を永続化する
      services.journald.settings.Journal.Storage = "persistent";

      # テスト側で合図を出すまで vertfx の起動を遅らせ、Chromium 起動画面の待機を確実に観測する
      systemd.services.vertfx.serviceConfig.ExecStartPre = lib.mkBefore [
        "${pkgs.bash}/bin/bash -c 'while [ ! -f /var/lib/vertfx-test-allow ]; do sleep 0.2; done'"
      ];

      virtualisation = {
        cores = 4;
        memorySize = 2048;
        qemu.options = [
          "-vga none"
          "-device virtio-gpu-pci,xres=800,yres=480"
        ];
      };
    };

  testScript = ''
    import json
    import re
    import textwrap
    import time

    CDP_WS_TEMPLATE = """
    import base64, json, os, socket, struct, time, urllib.request
    from urllib.parse import urlparse

    mode = __MODE__
    url_prefix = __URL_PREFIX__
    method = __METHOD__
    params = json.loads(__PARAMS__)
    allow_error = __ALLOW_ERROR__
    hold_secs = __HOLD_SECS__

    if mode == "browser":
        ver = json.loads(urllib.request.urlopen("http://127.0.0.1:9222/json/version", timeout=2).read())
        ws_url = ver["webSocketDebuggerUrl"]
    else:
        targets = json.loads(urllib.request.urlopen("http://127.0.0.1:9222/json", timeout=2).read())
        if not allow_error:
            for t in targets:
                if "chrome-error://" in t.get("url", ""):
                    raise AssertionError(f"unexpected chromium error page: {t}")
        matched = [t for t in targets if t.get("url", "").startswith(url_prefix)]
        assert matched, f"target not found for {url_prefix} in {[t.get('url') for t in targets]}"
        ws_url = matched[0]["webSocketDebuggerUrl"]

    u = urlparse(ws_url)
    sock = socket.create_connection((u.hostname, u.port), timeout=5)
    key = base64.b64encode(os.urandom(16)).decode()
    req = (
        f"GET {u.path} HTTP/1.1\\r\\n"
        f"Host: {u.hostname}:{u.port}\\r\\n"
        f"Upgrade: websocket\\r\\n"
        f"Connection: Upgrade\\r\\n"
        f"Sec-WebSocket-Key: {key}\\r\\n"
        f"Sec-WebSocket-Version: 13\\r\\n\\r\\n"
    )
    sock.sendall(req.encode())

    buf = b""
    while b"\\r\\n\\r\\n" not in buf:
        chunk = sock.recv(4096)
        if not chunk:
            raise RuntimeError("EOF during websocket handshake")
        buf += chunk
    head, buf = buf.split(b"\\r\\n\\r\\n", 1)
    assert b"101" in head.split(b"\\r\\n", 1)[0], f"handshake failed: {head!r}"

    def send_text(text: str):
        payload = text.encode()
        mask = os.urandom(4)
        header = bytearray([0x81])
        n = len(payload)
        if n < 126:
            header.append(0x80 | n)
        elif n < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack("!H", n))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack("!Q", n))
        header.extend(mask)
        masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
        sock.sendall(bytes(header) + masked)

    buf_list = [buf]

    def recv_exact(n: int) -> bytes:
        while len(buf_list[0]) < n:
            c = sock.recv(4096)
            if not c:
                raise RuntimeError("EOF reading ws frame")
            buf_list[0] += c
        out = buf_list[0][:n]
        buf_list[0] = buf_list[0][n:]
        return out

    def recv_text() -> str:
        while True:
            b1, b2 = recv_exact(2)
            opcode = b1 & 0x0F
            length = b2 & 0x7F
            if length == 126:
                length = struct.unpack("!H", recv_exact(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", recv_exact(8))[0]
            if b2 & 0x80:
                mask = recv_exact(4)
                raw = bytes(x ^ mask[i % 4] for i, x in enumerate(recv_exact(length)))
            else:
                raw = recv_exact(length)
            if opcode == 0x8:
                raise RuntimeError("websocket closed")
            if opcode == 0x9:
                continue
            return raw.decode()

    send_text(json.dumps({"id": 1, "method": method, "params": params}))
    while True:
        msg = json.loads(recv_text())
        if msg.get("id") == 1:
            if hold_secs > 0:
                time.sleep(hold_secs)
            sock.close()
            if "error" in msg:
                raise AssertionError(f"CDP error: {msg['error']}")
            print(json.dumps(msg.get("result", {})))
            break
    """

    def cdp_call(
        mode: str,
        method: str,
        params=None,
        url_prefix: str = "",
        allow_error: bool = False,
        hold_secs: float = 0.0,
    ):
        script = (
            textwrap.dedent(CDP_WS_TEMPLATE)
            .replace("__MODE__", json.dumps(mode))
            .replace("__URL_PREFIX__", json.dumps(url_prefix))
            .replace("__METHOD__", json.dumps(method))
            .replace("__PARAMS__", json.dumps(json.dumps(params or {})))
            .replace("__ALLOW_ERROR__", "True" if allow_error else "False")
            .replace("__HOLD_SECS__", str(hold_secs))
        )
        out = pi.succeed(f"python3 - <<'VERTFX_CDP_PY'\n{script}\nVERTFX_CDP_PY")
        return json.loads(out)

    def cdp_eval(url_prefix: str, expr: str, allow_error: bool = False):
        res = cdp_call(
            "page",
            "Runtime.evaluate",
            {"expression": expr, "returnByValue": True},
            url_prefix=url_prefix,
            allow_error=allow_error,
        )
        if "exceptionDetails" in res:
            raise AssertionError(f"eval exception: {res}")
        return res.get("result", {}).get("value")

    def cdp_page_call(
        url_prefix: str,
        method: str,
        params=None,
        allow_error: bool = False,
        hold_secs: float = 0.0,
    ):
        return cdp_call(
            "page",
            method,
            params=params,
            url_prefix=url_prefix,
            allow_error=allow_error,
            hold_secs=hold_secs,
        )

    def cdp_browser_call(method: str, params=None):
        return cdp_call("browser", method, params=params)

    pi.start(allow_reboot=True)
    pi.wait_for_unit("vertfx-tty.service")
    pi.wait_for_unit("cage-tty1.service")

    # Wayland ソケットと Chromium キオスクプロセスの起動を確かめる
    kiosk_uid = pi.succeed("id -u kiosk").strip()
    pi.wait_for_file(f"/run/user/{kiosk_uid}/wayland-0.lock")
    pi.wait_until_succeeds("pgrep -u kiosk -x chromium", timeout=60)
    cmdline = pi.succeed("tr '\\0' ' ' < /proc/$(pgrep -u kiosk -x chromium | head -n1)/cmdline")
    assert "--kiosk" in cmdline, f"missing --kiosk in {cmdline}"
    assert "--app=file:///etc/vertfx-kiosk/index.html" in cmdline, f"missing --app flag in {cmdline}"
    assert "--ozone-platform=wayland" in cmdline, f"missing --ozone-platform=wayland in {cmdline}"
    assert "--force-dark-mode" in cmdline, f"missing --force-dark-mode in {cmdline}"
    assert "--enable-logging=stderr" in cmdline, f"missing --enable-logging=stderr in {cmdline}"
    assert "--log-level=0" in cmdline, f"missing --log-level=0 in {cmdline}"

    # 1. vertfx 起動前でも Chromium エラーにならず、黒背景の起動画面「起動中…」が出ていることを確かめる
    pi.fail("curl -sf --max-time 1 http://127.0.0.1:8787/")
    pi.wait_until_succeeds("curl -sf http://127.0.0.1:9222/json | grep -q '/etc/vertfx-kiosk/index.html'", timeout=30)
    boot_info = None
    for _ in range(30):
        candidate = cdp_eval(
            "file:///etc/vertfx-kiosk/index.html",
            """(() => {
                if (document.readyState !== "complete") return null;
                const splash = document.getElementById("splash");
                const status = document.getElementById("status");
                const frame = document.getElementById("app");
                if (!splash || !status || !frame) return null;
                return {
                    state: splash.dataset.state,
                    hidden: splash.classList.contains("hidden"),
                    text: status.textContent?.trim(),
                    bg: getComputedStyle(document.body).backgroundColor,
                    cursor: getComputedStyle(document.body).cursor,
                    hasLogo: Boolean(document.querySelector(".logo svg")),
                    frameSrc: frame.getAttribute("src") || "",
                };
            })()""",
        )
        if candidate is not None:
            boot_info = candidate
            break
        time.sleep(0.2)
    assert boot_info is not None, "splash element did not appear in index.html"
    assert boot_info["state"] == "booting", f"unexpected boot state: {boot_info}"
    assert boot_info["hidden"] is False, f"splash should be visible during boot: {boot_info}"
    assert boot_info["text"] == "起動中…", f"unexpected boot text: {boot_info}"
    assert boot_info["bg"] == "rgb(0, 0, 0)", f"unexpected background: {boot_info}"
    assert boot_info["cursor"] == "none", f"cursor should be hidden: {boot_info}"
    assert boot_info["hasLogo"] is True, f"missing inline SVG logo: {boot_info}"
    assert boot_info["frameSrc"] == "", f"iframe src should wait for vertfx: {boot_info}"

    # 1-b. probe 後に iframe 読み込みが失敗した場合（recoverFromFailedLoad）でも、
    # エラー画面を見せず about:blank に戻して再試行から立ち直ることを確かめる
    pi.succeed(
        """setsid python3 -c 'import pathlib, socket; srv = socket.socket(); srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); srv.bind(("127.0.0.1", 8787)); srv.listen(4); srv.settimeout(15); pathlib.Path("/tmp/probe-fail-ready").write_text("1"); c, _ = srv.accept(); c.recv(4096); c.sendall(b"HTTP/1.1 200 OK\\r\\nContent-Length: 2\\r\\nConnection: close\\r\\n\\r\\nok"); c.close(); srv.close()' >/tmp/probe-fail.log 2>&1 </dev/null &"""
    )
    pi.wait_for_file("/tmp/probe-fail-ready")

    recovered = None
    for _ in range(40):
        info = cdp_eval(
            "file:///etc/vertfx-kiosk/index.html",
            """(() => {
                const splash = document.getElementById("splash");
                const status = document.getElementById("status");
                const frame = document.getElementById("app");
                return {
                    state: splash?.dataset.state,
                    hidden: splash?.classList.contains("hidden"),
                    retryCount: splash?.dataset.retryCount || "0",
                    lastError: splash?.dataset.lastError || "",
                    text: status?.textContent?.trim(),
                    frameSrc: frame?.getAttribute("src") || "",
                };
            })()""",
            allow_error=True,
        )
        assert info["hidden"] is False, f"splash must stay visible while recovering: {info}"
        if int(info["retryCount"]) >= 1 and info["frameSrc"] == "about:blank":
            recovered = info
            break
        time.sleep(0.5)
    assert recovered is not None, f"recoverFromFailedLoad did not trigger: {info}"
    assert recovered["state"] == "booting", f"unexpected recovery state: {recovered}"
    assert recovered["text"] == "起動中…", f"unexpected recovery text: {recovered}"
    assert recovered["lastError"] in ("no-ready-message", "start-timeout"), f"unexpected lastError: {recovered}"
    # 回復後は chrome-error:// ターゲットが消えていることも確かめる
    assert cdp_eval("file:///etc/vertfx-kiosk/index.html", "true") is True

    # 2. vertfx が応答すると UI へ切り替わることを確かめる
    pi.succeed("touch /var/lib/vertfx-test-allow")
    pi.wait_for_unit("vertfx.service")
    pi.wait_for_open_port(8787)

    pi.wait_until_succeeds(
        """python3 -c 'import json, urllib.request; ts = json.loads(urllib.request.urlopen("http://127.0.0.1:9222/json", timeout=2).read()); assert any(t.get("url", "").startswith("http://localhost:8787/?kiosk=1") for t in ts)'""",
        timeout=30,
    )

    def wait_splash_state(expected_state: str, expected_hidden: bool):
        def _check():
            info = cdp_eval(
                "file:///etc/vertfx-kiosk/index.html",
                """(() => {
                    const splash = document.getElementById("splash");
                    const status = document.getElementById("status");
                    return {
                        state: splash?.dataset.state,
                        hidden: splash?.classList.contains("hidden"),
                        text: status?.textContent?.trim(),
                        bg: getComputedStyle(document.body).backgroundColor,
                    };
                })()""",
            )
            return info["state"] == expected_state and info["hidden"] is expected_hidden, info

        for _ in range(60):
            ok, info = _check()
            if ok:
                return info
            time.sleep(0.5)
        raise AssertionError(f"timed out waiting for splash state={expected_state}, hidden={expected_hidden}, last={info}")

    wait_splash_state("ready", True)
    ui_info = cdp_eval(
        "http://localhost:8787/",
        """(() => ({
            isKioskClass: document.documentElement.classList.contains("is-kiosk"),
            cursor: getComputedStyle(document.body).cursor,
            hasTopbar: Boolean(document.querySelector(".topbar")),
            connectedDot: Boolean(document.querySelector(".dot.on")),
            hasCanvas: Boolean(document.querySelector(".canvas-wrap")),
        }))()""",
    )
    assert ui_info["isKioskClass"] is True, f"missing is-kiosk class: {ui_info}"
    assert ui_info["cursor"] == "none", f"UI cursor should be hidden in kiosk: {ui_info}"
    assert ui_info["hasTopbar"] is True and ui_info["connectedDot"] is True and ui_info["hasCanvas"] is True, f"UI not ready: {ui_info}"

    # 2-b. ウィンドウが全画面かつタブの無いアプリ窓であること、および全画面外れ時のログ出力を確かめる
    targets = json.loads(pi.succeed("curl -sf http://127.0.0.1:9222/json"))
    page_targets = [t for t in targets if t.get("type") == "page"]
    assert len(page_targets) == 1 and page_targets[0].get("url") == "file:///etc/vertfx-kiosk/index.html", (
        f"expected single app page target without browser tabs, got: {targets}"
    )
    splash_target = page_targets[0]

    win_info = cdp_browser_call("Browser.getWindowForTarget", {"targetId": splash_target["id"]})
    bounds = win_info.get("bounds", {})
    assert bounds.get("windowState") == "fullscreen", f"expected fullscreen window, got: {win_info}"
    assert (bounds.get("left"), bounds.get("top"), bounds.get("width"), bounds.get("height")) == (0, 0, 800, 480), (
        f"unexpected fullscreen bounds: {win_info}"
    )

    win_metrics = cdp_eval(
        "file:///etc/vertfx-kiosk/index.html",
        """(() => ({
            inner: [window.innerWidth, window.innerHeight],
            outer: [window.outerWidth, window.outerHeight],
            screen: [window.screen.width, window.screen.height],
            fsMatch: window.matchMedia("(display-mode: fullscreen)").matches,
        }))()""",
    )
    assert win_metrics["inner"] == [800, 480], f"unexpected inner size: {win_metrics}"
    assert win_metrics["outer"] == [800, 480], f"unexpected outer size: {win_metrics}"
    assert win_metrics["screen"] == [800, 480], f"unexpected screen size: {win_metrics}"
    assert win_metrics["fsMatch"] is True, f"display-mode: fullscreen should match: {win_metrics}"

    # 通常起動時は全画面外れの誤検出ログが出ないこと（窓操作の前に確かめる）
    initial_cage_log = pi.succeed("journalctl -t cage --no-pager")
    assert "全画面が外れている可能性を検出" not in initial_cage_log, (
        f"unexpected mismatch log on healthy fullscreen startup:\n{initial_cage_log}"
    )

    # 全画面が外れて（cage により maximized になって）も、タブやアドレスバーは出ず inner サイズが保たれること
    cdp_browser_call(
        "Browser.setWindowBounds",
        {
            "windowId": win_info["windowId"],
            "bounds": {"windowState": "normal", "left": 20, "top": 20, "width": 640, "height": 360},
        },
    )
    win_after_normal = None
    for _ in range(20):
        win_after_normal = cdp_browser_call("Browser.getWindowForTarget", {"targetId": splash_target["id"]})
        if win_after_normal.get("bounds", {}).get("windowState") == "maximized":
            break
        time.sleep(0.2)
    assert win_after_normal is not None and win_after_normal.get("bounds", {}).get("windowState") == "maximized", (
        f"expected windowState to leave fullscreen for maximized, got: {win_after_normal}"
    )
    app_inner_after = cdp_eval("file:///etc/vertfx-kiosk/index.html", "[window.innerWidth, window.innerHeight]")
    assert app_inner_after == [800, 480], f"app window lost viewport height (browser chrome appeared?): {app_inner_after}"

    cdp_browser_call(
        "Browser.setWindowBounds",
        {"windowId": win_info["windowId"], "bounds": {"windowState": "fullscreen"}},
    )
    win_restored = None
    for _ in range(20):
        win_restored = cdp_browser_call("Browser.getWindowForTarget", {"targetId": splash_target["id"]})
        if win_restored.get("bounds", {}).get("windowState") == "fullscreen":
            break
        time.sleep(0.2)
    assert win_restored is not None and win_restored.get("bounds", {}).get("windowState") == "fullscreen", (
        f"failed to restore fullscreen: {win_restored}"
    )

    # 画面サイズと窓サイズの食い違いを擬似的に起こすと、journal に記録され、復帰も記録されること
    # CDP の Emulation.setDeviceMetricsOverride はセッション終了で解除されるため、1 秒間接続を保持して発火させる
    cdp_page_call(
        "file:///etc/vertfx-kiosk/index.html",
        "Emulation.setDeviceMetricsOverride",
        {
            "width": 800,
            "height": 400,
            "screenWidth": 800,
            "screenHeight": 480,
            "deviceScaleFactor": 1,
            "mobile": False,
        },
        hold_secs=1.0,
    )
    pi.wait_until_succeeds(
        "journalctl -t cage --no-pager | grep -q '全画面が外れている可能性を検出' && "
        "journalctl -t cage --no-pager | grep -q 'inner=800x400' && "
        "journalctl -t cage --no-pager | grep -q '全画面へ復帰'",
        timeout=15,
    )

    # 3. vertfx を止めてもエラーページにならず「再接続中…」になり、再開すると UI に戻ることを確かめる
    pi.succeed("systemctl stop vertfx.service")
    reconn_info = wait_splash_state("reconnecting", False)
    assert reconn_info["text"] == "再接続中…", f"unexpected reconnect text: {reconn_info}"
    assert reconn_info["bg"] == "rgb(0, 0, 0)", f"unexpected reconnect bg: {reconn_info}"

    pi.succeed("systemctl start vertfx.service")
    pi.wait_for_open_port(8787)
    wait_splash_state("ready", True)
    resumed_dot = cdp_eval("http://localhost:8787/", "Boolean(document.querySelector('.dot.on'))")
    assert resumed_dot is True, "UI did not reconnect cleanly"

    # 3-b. shutting_down 通知を受けたあとは「終了中…」を出し続け、接続切れや reconnecting 通知でも戻らないことを確かめる
    cdp_eval(
        "http://localhost:8787/",
        "window.parent.postMessage({ type: 'vertfx-kiosk', status: 'shutting_down' }, '*')",
    )
    shut_info = wait_splash_state("shutting_down", False)
    assert shut_info["text"] == "終了中…", f"unexpected shutting_down text: {shut_info}"
    assert shut_info["bg"] == "rgb(0, 0, 0)", f"unexpected shutting_down bg: {shut_info}"

    cdp_eval(
        "http://localhost:8787/",
        "window.parent.postMessage({ type: 'vertfx-kiosk', status: 'reconnecting' }, '*')",
    )
    pi.succeed("systemctl stop vertfx.service")
    time.sleep(1.0)
    still_shut = wait_splash_state("shutting_down", False)
    assert still_shut["text"] == "終了中…", f"shutting_down reverted after stop: {still_shut}"
    pi.succeed("systemctl start vertfx.service")
    pi.wait_for_open_port(8787)
    # 電源オフ失敗などで UI が ready を返したときは通常画面へ復帰できることも確かめる
    cdp_eval(
        "http://localhost:8787/",
        "window.parent.postMessage({ type: 'vertfx-kiosk', status: 'ready' }, '*')",
    )
    wait_splash_state("ready", True)

    # Plymouth・カーネル引数・カーソル設定を確かめる
    kernel_cmdline = pi.succeed("cat /proc/cmdline")
    for param in ("quiet", "splash", "vt.global_cursor_default=0"):
        assert param in kernel_cmdline, f"missing {param} in /proc/cmdline: {kernel_cmdline}"

    plymouth_conf = pi.succeed("cat /etc/plymouth/plymouthd.conf")
    assert "Theme=vertfx" in plymouth_conf, f"unexpected plymouthd.conf: {plymouth_conf}"
    for asset in ("logo.png", "msg-boot.png", "msg-updates.png", "msg-reboot.png", "msg-shutdown.png", "vertfx.script"):
        pi.succeed(f"test -f /etc/plymouth/themes/vertfx/{asset}")

    quit_exec = pi.succeed("systemctl show -p ExecStart --value plymouth-quit.service")
    assert "--retain-splash" in quit_exec, f"missing --retain-splash in plymouth-quit: {quit_exec}"

    reboot_after = pi.succeed("systemctl show -p After --value plymouth-reboot.service")
    reboot_post = pi.succeed("systemctl show -p ExecStartPost --value plymouth-reboot.service")
    poweroff_after = pi.succeed("systemctl show -p After --value plymouth-poweroff.service")
    assert "cage-tty1.service" in reboot_after, f"plymouth-reboot missing After=cage-tty1.service: {reboot_after}"
    assert "vertfx-plymouth-reboot-splash" in reboot_post, f"plymouth-reboot missing updating splash hook: {reboot_post}"
    assert "cage-tty1.service" in poweroff_after, f"plymouth-poweroff missing After=cage-tty1.service: {poweroff_after}"

    cage_env = pi.succeed("systemctl show -p Environment --value cage-tty1.service")
    assert "XCURSOR_THEME=empty" in cage_env, f"missing XCURSOR_THEME=empty in cage-tty1: {cage_env}"

    # cage が実際に引き継いだ XCURSOR_PATH を先頭から辿ったとき、"default" と "empty" 双方のカーソルが
    # 他テーマに上書きされず vertfx-empty-cursor の 1x1 完全透明 Xcursor ファイルへ解決されることを確かめる
    xcursor_check = textwrap.dedent("""
        import pathlib, struct, subprocess

        cage_pid = subprocess.check_output(["pgrep", "-u", "kiosk", "-f", "/bin/cage"], text=True).splitlines()[0].strip()
        raw_env = pathlib.Path(f"/proc/{cage_pid}/environ").read_bytes().split(b"\\0")
        env_map = {}
        for item in raw_env:
            if b"=" in item:
                k, v = item.split(b"=", 1)
                env_map[k.decode()] = v.decode()

        assert env_map.get("XCURSOR_THEME") == "empty", f"unexpected cage XCURSOR_THEME: {env_map}"
        search_dirs = [pathlib.Path(p) for p in env_map.get("XCURSOR_PATH", "").split(":") if p]
        assert any("vertfx-empty-cursor" in str(d) for d in search_dirs), (
            f"missing vertfx-empty-cursor in cage XCURSOR_PATH: {search_dirs}"
        )

        def resolve_theme_dir(theme: str) -> pathlib.Path:
            for d in search_dirs:
                candidate = d / theme
                if candidate.is_dir():
                    return candidate
            raise AssertionError(f"theme {theme!r} not found in XCURSOR_PATH: {search_dirs}")

        default_dir = resolve_theme_dir("default")
        empty_dir = resolve_theme_dir("empty")
        assert "vertfx-empty-cursor" in str(default_dir), f"default resolved to unexpected dir: {default_dir}"
        assert "vertfx-empty-cursor" in str(empty_dir), f"empty resolved to unexpected dir: {empty_dir}"

        default_theme = (default_dir / "index.theme").read_text()
        assert "Name=default" in default_theme and "Inherits=empty" in default_theme, default_theme

        for theme_dir in (default_dir, empty_dir):
            for name in ("default", "left_ptr"):
                cur = theme_dir / "cursors" / name
                assert cur.exists(), f"missing cursor {cur}"
                data = cur.read_bytes()
                magic, hdr_size, _ver, ntoc = struct.unpack_from("<4sIII", data, 0)
                assert magic == b"Xcur" and ntoc >= 1, f"invalid Xcursor header in {cur}: {magic!r}, ntoc={ntoc}"
                img_pos = None
                for i in range(ntoc):
                    ctype, _subtype, pos = struct.unpack_from("<III", data, hdr_size + i * 12)
                    if ctype == 0xFFFD0002:
                        img_pos = pos
                        break
                assert img_pos is not None, f"no image chunk in {cur}"
                chdr, _ctype, _csub, _cver, width, height, _xh, _yh, _delay = struct.unpack_from("<9I", data, img_pos)
                pixels = data[img_pos + chdr : img_pos + chdr + width * height * 4]
                assert (width, height) == (1, 1), f"expected 1x1 cursor in {cur}, got {width}x{height}"
                assert pixels == b"\\x00\\x00\\x00\\x00", f"expected transparent cursor in {cur}, got {pixels!r}"
    """).strip()
    pi.succeed(f"python3 - <<'VERTFX_XCURSOR_PY'\n{xcursor_check}\nVERTFX_XCURSOR_PY")

    # キオスクの日本語表示に使う CJK フォントが既定の sans-serif になっていることを確かめる
    sans = pi.succeed("${pkgs.fontconfig.bin}/bin/fc-match -f '%{family}' 'sans-serif:lang=ja'")
    assert "Noto Sans CJK JP" in sans, f"unexpected sans-serif font: {sans}"

    # vertfx-tty が tty2 に移っていることを確かめる
    tty_path = pi.succeed("systemctl show -p TTYPath --value vertfx-tty.service").strip()
    assert tty_path == "/dev/tty2", f"expected /dev/tty2, got {tty_path}"

    # vertfx が vertfx.slice にいて cpuset が 0-3、それ以外が 0-1 であることを確かめる
    vertfx_slice = pi.succeed("systemctl show -p Slice --value vertfx.service").strip()
    assert vertfx_slice == "vertfx.slice", f"expected vertfx.slice, got {vertfx_slice}"

    vertfx_cpus = pi.succeed("cat /sys/fs/cgroup/vertfx.slice/cpuset.cpus.effective").strip()
    assert vertfx_cpus == "0-3", f"expected vertfx.slice cpuset 0-3, got {vertfx_cpus}"

    system_cpus = pi.succeed("cat /sys/fs/cgroup/system.slice/cpuset.cpus.effective").strip()
    assert system_cpus == "0-1", f"expected system.slice cpuset 0-1, got {system_cpus}"

    user_cpus = pi.succeed("cat /sys/fs/cgroup/user.slice/cpuset.cpus.effective").strip()
    assert user_cpus == "0-1", f"expected user.slice cpuset 0-1, got {user_cpus}"

    init_cpus = pi.succeed("cat /sys/fs/cgroup/init.scope/cpuset.cpus.effective").strip()
    assert init_cpus == "0-1", f"expected init.scope cpuset 0-1, got {init_cpus}"

    # リアルタイム用カーネル引数が入ることを確かめる
    for param in ("threadirqs", "irqaffinity=0-1", "nohz_full=2-3", "rcu_nocbs=2-3"):
        assert param in kernel_cmdline, f"missing {param} in /proc/cmdline: {kernel_cmdline}"

    # 音声スレッド（audio-clock）が SCHED_FIFO・優先度 70・コア 2 固定で、
    # ほかのスレッドがコア 0-1 に寄っていることを確かめる
    rt_check = textwrap.dedent("""
        import pathlib, subprocess, time

        pid = subprocess.check_output(
            ["systemctl", "show", "-p", "MainPID", "--value", "vertfx.service"], text=True
        ).strip()
        assert pid and pid != "0", f"invalid vertfx MainPID: {pid!r}"

        def read_allowed(tid: str) -> str:
            for line in pathlib.Path(f"/proc/{pid}/task/{tid}/status").read_text().splitlines():
                if line.startswith("Cpus_allowed_list:"):
                    return line.split()[1]
            raise AssertionError(f"Cpus_allowed_list missing for tid={tid}")

        last_err = None
        for _ in range(30):
            ps_out = subprocess.check_output(
                ["ps", "-eLo", "tid,cls,rtprio,psr,comm", "-p", pid, "--no-headers"], text=True
            )
            audio_threads = []
            helpers = []
            other_threads = []
            for line in ps_out.splitlines():
                parts = line.split(None, 4)
                if len(parts) < 5:
                    continue
                tid, cls, rtprio, psr, comm = parts
                allowed = read_allowed(tid)
                entry = (tid, cls, rtprio, psr, comm, allowed)
                if comm == "audio-helper":
                    helpers.append(entry)
                elif comm == "audio-clock":
                    audio_threads.append(entry)
                else:
                    other_threads.append(entry)
            try:
                assert len(helpers) == 1, f"expected 1 audio-helper: {helpers}"
                htid, hcls, hprio, _, _, hcpu = helpers[0]
                assert (hcls, hprio, hcpu) == ("FF", "70", "3"), f"unexpected audio-helper: {helpers}"
                assert audio_threads, f"audio-clock thread not found:\\n{ps_out}"
                for tid, cls, rtprio, psr, comm, allowed in audio_threads:
                    assert cls == "FF", f"audio-clock is not SCHED_FIFO: {cls} (tid={tid}, rtprio={rtprio})"
                    assert rtprio == "70", f"audio-clock rtprio != 70: {rtprio} (tid={tid})"
                    assert allowed == "2", f"audio-clock Cpus_allowed_list != 2: {allowed} (tid={tid}, psr={psr})"
                for tid, cls, rtprio, psr, comm, allowed in other_threads:
                    assert allowed == "0-1", f"non-audio thread {comm} (tid={tid}) allowed={allowed}, expected 0-1"
                    assert cls != "FF", f"non-audio thread {comm} (tid={tid}) unexpectedly SCHED_FIFO"
                last_err = None
                break
            except AssertionError as e:
                last_err = e
                time.sleep(0.2)

        if last_err is not None:
            raise last_err
    """).strip()
    pi.succeed(f"python3 - <<'VERTFX_RT_PY'\n{rt_check}\nVERTFX_RT_PY")

    # 擬似デバイス（VERTFX_AUDIO_FAKE=hxstomp）の経路と、バッファサイズ変更による開き直し後にも
    # 新しい音声スレッド（audio-fake）が SCHED_FIFO・優先度 70・コア 2 に固定されることを確かめる
    fake_rt_check = textwrap.dedent("""
        import base64, json, os, pathlib, socket, struct, subprocess, time

        subprocess.run(["rm", "-rf", "/tmp/vertfx-fake-test"], check=True)
        subprocess.run(["mkdir", "-p", "/tmp/vertfx-fake-test/nams"], check=True)
        subprocess.run(["chown", "-R", "vertfx:vertfx", "/tmp/vertfx-fake-test"], check=True)
        subprocess.run(["systemctl", "stop", "vertfx-fake-test.service"], check=False)
        subprocess.run(["systemctl", "reset-failed", "vertfx-fake-test.service"], check=False)

        subprocess.run([
            "systemd-run",
            "--unit=vertfx-fake-test",
            "-p", "Slice=vertfx.slice",
            "-p", "User=vertfx",
            "-p", "Group=vertfx",
            "-p", "LimitRTPRIO=95",
            "-p", "LimitMEMLOCK=infinity",
            "-p", "WorkingDirectory=/tmp/vertfx-fake-test",
            "--setenv=VERTFX_LISTEN=127.0.0.1:8788",
            "--setenv=VERTFX_GRAPH=/tmp/vertfx-fake-test/graph.json",
            "--setenv=VERTFX_BUNDLED_NAMS=/run/current-system/sw/share/vertfx/nams/bundled",
            "--setenv=VERTFX_NAMS=/tmp/vertfx-fake-test/nams",
            "--setenv=VERTFX_SAMPLES=/run/current-system/sw/share/vertfx/samples",
            "--setenv=VERTFX_IRS=/run/current-system/sw/share/vertfx/irs",
            "--setenv=VERTFX_AUDIO_CPUS=2",
            "--setenv=VERTFX_HELPER_CPU=3",
            "--setenv=VERTFX_OTHER_CPUS=0-1",
            "--setenv=VERTFX_AUDIO_FAKE=hxstomp",
            "/run/current-system/sw/bin/vertfx",
            "serve",
        ], check=True)

        def read_allowed(pid: str, tid: str) -> str:
            for line in pathlib.Path(f"/proc/{pid}/task/{tid}/status").read_text().splitlines():
                if line.startswith("Cpus_allowed_list:"):
                    return line.split()[1]
            raise AssertionError(f"Cpus_allowed_list missing for tid={tid}")

        def verify_fake_thread(pid: str, prev_tid=None) -> tuple:
            last_err = None
            for _ in range(30):
                ps_out = subprocess.check_output(
                    ["ps", "-eLo", "tid,cls,rtprio,psr,comm", "-p", pid, "--no-headers"], text=True
                )
                audio_threads = []
                helpers = []
                other_threads = []
                for line in ps_out.splitlines():
                    parts = line.split(None, 4)
                    if len(parts) < 5:
                        continue
                    tid, cls, rtprio, psr, comm = parts
                    allowed = read_allowed(pid, tid)
                    entry = (tid, cls, rtprio, psr, comm, allowed)
                    if comm == "audio-helper":
                        helpers.append(entry)
                    elif comm == "audio-fake":
                        audio_threads.append(entry)
                    else:
                        other_threads.append(entry)
                try:
                    assert len(helpers) == 1, f"expected 1 audio-helper: {helpers}"
                    htid, hcls, hprio, _, _, hcpu = helpers[0]
                    assert (hcls, hprio, hcpu) == ("FF", "70", "3"), f"unexpected audio-helper: {helpers}"
                    assert len(audio_threads) == 1, f"expected 1 audio-fake thread:\\n{ps_out}"
                    tid, cls, rtprio, psr, comm, allowed = audio_threads[0]
                    if prev_tid is not None:
                        assert (tid != prev_tid[0] and htid != prev_tid[1]), f"audio-fake thread was not recreated after reopen: tid={tid}"
                    assert cls == "FF", f"audio-fake is not SCHED_FIFO: {cls} (tid={tid}, rtprio={rtprio})"
                    assert rtprio == "70", f"audio-fake rtprio != 70: {rtprio} (tid={tid})"
                    assert allowed == "2", f"audio-fake Cpus_allowed_list != 2: {allowed} (tid={tid}, psr={psr})"
                    for otid, ocls, _ortprio, _opsr, ocomm, oallowed in other_threads:
                        assert oallowed == "0-1", f"non-audio thread {ocomm} (tid={otid}) allowed={oallowed}, expected 0-1"
                        assert ocls != "FF", f"non-audio thread {ocomm} (tid={otid}) unexpectedly SCHED_FIFO"
                    return tid, htid
                except AssertionError as e:
                    last_err = e
                    time.sleep(0.2)
            raise last_err

        sock = None
        try:
            # ポート 8788 の起動待ち
            for _ in range(50):
                try:
                    sock = socket.create_connection(("127.0.0.1", 8788), timeout=2)
                    break
                except OSError:
                    time.sleep(0.2)
            assert sock is not None, "vertfx-fake-test did not open port 8788"

            key = base64.b64encode(os.urandom(16)).decode()
            req = (
                "GET /ws HTTP/1.1\\r\\n"
                "Host: 127.0.0.1:8788\\r\\n"
                "Upgrade: websocket\\r\\n"
                "Connection: Upgrade\\r\\n"
                f"Sec-WebSocket-Key: {key}\\r\\n"
                "Sec-WebSocket-Version: 13\\r\\n\\r\\n"
            )
            sock.sendall(req.encode())
            buf = b""
            while b"\\r\\n\\r\\n" not in buf:
                chunk = sock.recv(4096)
                if not chunk:
                    raise RuntimeError("EOF during fake ws handshake")
                buf += chunk
            head, buf = buf.split(b"\\r\\n\\r\\n", 1)
            assert b"101" in head.split(b"\\r\\n", 1)[0], f"fake ws handshake failed: {head!r}"
            buf_list = [buf]

            def recv_exact(n: int) -> bytes:
                while len(buf_list[0]) < n:
                    c = sock.recv(4096)
                    if not c:
                        raise RuntimeError("EOF reading fake ws frame")
                    buf_list[0] += c
                out = buf_list[0][:n]
                buf_list[0] = buf_list[0][n:]
                return out

            def recv_json():
                while True:
                    b1, b2 = recv_exact(2)
                    opcode = b1 & 0x0F
                    length = b2 & 0x7F
                    if length == 126:
                        length = struct.unpack("!H", recv_exact(2))[0]
                    elif length == 127:
                        length = struct.unpack("!Q", recv_exact(8))[0]
                    if b2 & 0x80:
                        mask = recv_exact(4)
                        raw = bytes(x ^ mask[i % 4] for i, x in enumerate(recv_exact(length)))
                    else:
                        raw = recv_exact(length)
                    if opcode == 0x9:
                        continue
                    if opcode == 0x1:
                        return json.loads(raw.decode())

            def send_json(obj):
                payload = json.dumps(obj).encode()
                mask = os.urandom(4)
                header = bytearray([0x81])
                n = len(payload)
                if n < 126:
                    header.append(0x80 | n)
                elif n < 65536:
                    header.append(0x80 | 126)
                    header.extend(struct.pack("!H", n))
                else:
                    header.append(0x80 | 127)
                    header.extend(struct.pack("!Q", n))
                header.extend(mask)
                masked = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
                sock.sendall(bytes(header) + masked)

            def wait_msg(pred):
                deadline = time.time() + 10
                while time.time() < deadline:
                    msg = recv_json()
                    if msg.get("t") == "error":
                        raise AssertionError(f"server error: {msg}")
                    if pred(msg):
                        return msg
                raise AssertionError("timed out waiting for expected ws message")

            init_state = wait_msg(lambda m: m.get("t") == "state")
            existing_ids = {n["id"] for n in init_state["graph"]["nodes"]}
            send_json({"t": "add_node", "kind": "input", "x": 100, "y": 100})
            added_graph = wait_msg(lambda m: m.get("t") == "live" and any(n["id"] not in existing_ids for n in m["graph"]["nodes"]))
            new_ids = [n["id"] for n in added_graph["graph"]["nodes"] if n["id"] not in existing_ids]
            assert len(new_ids) == 1, f"expected 1 new node, got {new_ids}"
            in_id = new_ids[0]

            dev_id = "device:alsa:hw:CARD=Stomp,DEV=0"
            send_json({"t": "node_port", "id": in_id, "port": f"ch:1@{dev_id}"})
            wait_msg(lambda m: m.get("t") == "state" and m.get("interface") == dev_id)

            fake_pid = subprocess.check_output(
                ["systemctl", "show", "-p", "MainPID", "--value", "vertfx-fake-test.service"], text=True
            ).strip()
            assert fake_pid and fake_pid != "0", f"invalid fake MainPID: {fake_pid!r}"

            tid1 = verify_fake_thread(fake_pid)

            send_json({"t": "set_buffer_size", "size": 256})
            wait_msg(lambda m: m.get("t") == "state" and m.get("buffer_size") == 256)

            verify_fake_thread(fake_pid, prev_tid=tid1)
            status = wait_msg(lambda m: m.get("t") == "status" and (m.get("pipeline") or {}).get("helper_load", 0) > 0)
            pipeline = status["pipeline"]
            assert pipeline["cpu"] == "3" and not pipeline["error"] and not pipeline["stalled"], pipeline
        finally:
            if sock is not None:
                sock.close()
            subprocess.run(["systemctl", "stop", "vertfx-fake-test.service"], check=False)
            subprocess.run(["rm", "-rf", "/tmp/vertfx-fake-test"], check=False)
    """).strip()
    pi.succeed(f"python3 - <<'VERTFX_FAKE_RT_PY'\n{fake_rt_check}\nVERTFX_FAKE_RT_PY")

    chromium_pid = pi.succeed("pgrep -u kiosk -x chromium | head -n1").strip()
    chromium_allowed = pi.succeed(f"awk '/^Cpus_allowed_list:/ {{print $2}}' /proc/{chromium_pid}/status").strip()
    assert chromium_allowed == "0-1", f"expected chromium Cpus_allowed_list 0-1, got {chromium_allowed}"

    # メモリ制限・保護・OOM 優先度・リアルタイム制限を確かめる
    vertfx_cgroup = pi.succeed("systemctl show -p ControlGroup --value vertfx.service").strip()
    vertfx_mem_min = pi.succeed(f"cat /sys/fs/cgroup{vertfx_cgroup}/memory.min").strip()
    assert int(vertfx_mem_min) == 512 * 1024 * 1024, f"unexpected vertfx memory.min: {vertfx_mem_min}"

    cage_cgroup = pi.succeed("systemctl show -p ControlGroup --value cage-tty1.service").strip()
    cage_mem_high = pi.succeed(f"cat /sys/fs/cgroup{cage_cgroup}/memory.high").strip()
    assert int(cage_mem_high) == 1536 * 1024 * 1024, f"unexpected cage memory.high: {cage_mem_high}"

    cage_mem_max = pi.succeed(f"cat /sys/fs/cgroup{cage_cgroup}/memory.max").strip()
    assert int(cage_mem_max) == 2 * 1024 * 1024 * 1024, f"unexpected cage memory.max: {cage_mem_max}"

    vertfx_oom = int(pi.succeed("systemctl show -p OOMScoreAdjust --value vertfx.service").strip())
    cage_oom = int(pi.succeed("systemctl show -p OOMScoreAdjust --value cage-tty1.service").strip())
    assert vertfx_oom < 0 and cage_oom > 0, f"unexpected OOMScoreAdjust: vertfx={vertfx_oom}, cage={cage_oom}"

    rtprio = pi.succeed("systemctl show -p LimitRTPRIO --value vertfx.service").strip()
    memlock = pi.succeed("systemctl show -p LimitMEMLOCK --value vertfx.service").strip()
    assert rtprio == "95", f"unexpected LimitRTPRIO: {rtprio}"
    assert memlock == "infinity", f"unexpected LimitMEMLOCK: {memlock}"

    # 4. OTA 目印があるとき vertfx-plymouth-reboot-splash が change-mode --updates を呼ぶことを確かめる
    m = re.search(r"(/nix/store/\S+-vertfx-plymouth-reboot-splash)", reboot_post)
    assert m, f"could not extract reboot splash script path from: {reboot_post}"
    reboot_splash_bin = m.group(1)
    pi.succeed(
        "setsid plymouthd --mode=reboot --no-daemon --tty=/dev/tty3 --debug --debug-file=/tmp/plymouth-reboot.log >/dev/null 2>&1 </dev/null &"
    )
    pi.wait_until_succeeds("plymouth --ping", timeout=15)
    pi.succeed("mkdir -p /run/vertfx-system && touch /run/vertfx-system/updating")
    pi.succeed(reboot_splash_bin)
    pi.succeed("rm -f /run/vertfx-system/updating")
    pi.succeed("plymouth quit")
    plymouth_log = pi.succeed("cat /tmp/plymouth-reboot.log")
    assert "updates" in plymouth_log and "updating" in plymouth_log, f"updates mode was not applied: {plymouth_log}"

    # 5. 再起動時は cage-tty1 が停止してから vertfx が停止することを確かめる
    pi.succeed("systemctl reboot")
    pi.wait_for_qmp_event(lambda e: e.get("event") == "RESET", timeout=120)
    pi.connected = False
    pi.connect()
    pi.wait_for_unit("multi-user.target")
    pi.wait_for_unit("cage-tty1.service")

    stop_journal = pi.succeed("journalctl -b -1 --no-pager -u cage-tty1.service -u vertfx.service")
    cage_deact = stop_journal.rfind("cage-tty1.service: Deactivated successfully.")
    vertfx_stop = stop_journal.rfind("Stopped vertfx guitar processor.")
    assert cage_deact != -1 and vertfx_stop != -1, f"missing stop entries in journal:\n{stop_journal}"
    assert cage_deact < vertfx_stop, f"vertfx stopped before cage-tty1:\n{stop_journal}"
  '';
}
