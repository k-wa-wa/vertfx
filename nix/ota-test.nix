{
  pkgs,
  vertfx,
}:

let
  evalConfig = import (pkgs.path + "/nixos/lib/eval-config.nix");

  # テスト専用の署名鍵と SSH 鍵をビルド時に生成し、リポジトリに秘密鍵を残さない
  testCacheKeys =
    pkgs.runCommand "vertfx-ota-test-cache-keys"
      {
        nativeBuildInputs = [ pkgs.nix ];
      }
      ''
        mkdir -p $out
        nix --extra-experimental-features nix-command key generate-secret --key-name vertfx-test-cache-1 > $out/secret
        nix --extra-experimental-features nix-command key convert-secret-to-public < $out/secret > $out/public
      '';

  testSshKey =
    pkgs.runCommand "vertfx-ota-test-ssh-key"
      {
        nativeBuildInputs = [ pkgs.openssh ];
      }
      ''
        mkdir -p $out
        ssh-keygen -q -t ed25519 -N "" -C vertfx-ota-test -f $out/id_ed25519
      '';

  cachePublicKey = builtins.readFile "${testCacheKeys}/public";

  commitGen1 = "1111111111111111111111111111111111111111";
  commitGen2 = "2222222222222222222222222222222222222222";
  commitGen3Broken = "3333333333333333333333333333333333333333";

  # Pi 相当の共通 NixOS 設定（VM のブートローダー + /boot/firmware + OTA + OpenSSH）
  mkPiModule =
    {
      commit,
      broken ? false,
    }:
    { lib, pkgs, ... }:
    {
      imports = [
        ./hostname.nix
        ./ota.nix
      ];

      _module.args = {
        inherit vertfx;
      };

      networking.hostName = lib.mkForce "vertfx";
      # 実機（wifi.nix）と同様に NetworkManager を動かした状態でホスト名保持を確かめる
      networking.networkmanager.enable = true;

      virtualisation = {
        useBootLoader = true;
        diskSize = 4096;
        emptyDiskImages = [ 64 ];
        cores = 2;
        memorySize = 1536;
      };

      # 実機（sd-image-raspberrypi.nix）と同様に /boot/firmware に vfat 区画を automount する
      virtualisation.fileSystems."/boot/firmware" = {
        device = "/dev/disk/by-label/FIRMWARE";
        fsType = "vfat";
        options = [
          "nofail"
          "noatime"
          "noauto"
          "x-systemd.automount"
          "x-systemd.idle-timeout=1min"
        ];
      };

      # テスト用の偽 Release（平らな名前・302 転送・署名付き）だけを substituter にする
      nix.settings.substituters = lib.mkForce [ "http://cache:8000/cache" ];

      vertfx.ota = {
        gitCommit = commit;
        substituter = "http://cache:8000/cache";
        publicKey = cachePublicKey;
        releaseApiUrl = "http://cache:8000/api/releases/tags/cache";
        bootTimeoutSecs = 15;
      };

      users.mutableUsers = false;
      users.allowNoPasswordLogin = true;
      users.users.root.hashedPasswordFile = lib.mkForce null;
      users.users.root.hashedPassword = "*";
      users.users.root.openssh.authorizedKeys.keyFiles = [ "${testSshKey}/id_ed25519.pub" ];

      services.openssh = {
        enable = true;
        settings = {
          PasswordAuthentication = false;
          KbdInteractiveAuthentication = false;
          PermitRootLogin = "prohibit-password";
        };
      };
      systemd.services.sshd.wantedBy = lib.mkForce [ ];

      users.users.vertfx = {
        isSystemUser = true;
        group = "vertfx";
        extraGroups = [ "audio" ];
      };
      users.groups.vertfx = { };

      systemd.services.vertfx = {
        description = "vertfx server (OTA test)";
        wantedBy = [ "multi-user.target" ];
        after = [ "network-online.target" ];
        wants = [ "network-online.target" ];
        environment = {
          VERTFX_LISTEN = "0.0.0.0:8787";
          VERTFX_GRAPH = "/var/lib/vertfx/graph.json";
          VERTFX_BUNDLED_NAMS = "${vertfx}/share/vertfx/nams/bundled";
          VERTFX_NAMS = "/var/lib/vertfx/nams";
          VERTFX_SAMPLES = "${vertfx}/share/vertfx/samples";
          VERTFX_IRS = "${vertfx}/share/vertfx/irs";
        };
        serviceConfig = {
          User = "vertfx";
          Group = "vertfx";
          StateDirectory = "vertfx";
          WorkingDirectory = "/var/lib/vertfx";
          ExecStartPre = "${pkgs.coreutils}/bin/mkdir -p /var/lib/vertfx/nams";
          ExecStart = if broken then "${pkgs.coreutils}/bin/sleep infinity" else "${vertfx}/bin/vertfx serve";
          Restart = "always";
          RestartSec = "2s";
        };
      };

      environment.systemPackages = with pkgs; [
        curl
        dosfstools
        jq
        openssh
        qrencode
        util-linux
      ];
    };

  mkExtraToplevel =
    {
      piNetworkConfig,
      piUdevRules,
      commit,
      broken ? false,
    }:
    (evalConfig {
      system = null;
      modules = [
        (pkgs.path + "/nixos/modules/virtualisation/qemu-vm.nix")
        (pkgs.path + "/nixos/lib/testing/nixos-test-base.nix")
        piNetworkConfig
        {
          nixpkgs.hostPlatform = pkgs.stdenv.hostPlatform.system;
          system.stateVersion = "26.05";
          boot.initrd.services.udev.rules = piUdevRules;
        }
        (mkPiModule { inherit commit broken; })
      ];
    }).config.system.build.toplevel;

  # 偽の GitHub Release API + 302 転送付き Nix バイナリキャッシュサーバー
  fakeReleaseServer = pkgs.writeText "fake-release-server.py" ''
    import http.server
    import json
    import os
    import sys
    from pathlib import Path

    CACHE_DIR = Path(sys.argv[1])
    PORT = int(sys.argv[2])
    BASE = f"http://cache:{PORT}"

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_HEAD(self):
            self.handle_get(head_only=True)

        def do_GET(self):
            self.handle_get(head_only=False)

        def handle_get(self, head_only: bool):
            path = self.path.split("?", 1)[0]
            if path == "/api/releases/tags/cache":
                assets = []
                for idx, entry in enumerate(sorted(CACHE_DIR.iterdir()), start=1):
                    if not entry.is_file():
                        continue
                    assets.append({
                        "id": idx,
                        "name": entry.name,
                        "browser_download_url": f"{BASE}/download/{entry.name}",
                        "updated_at": "2026-12-14T05:00:00Z",
                        "created_at": "2026-12-14T05:00:00Z",
                    })
                body = json.dumps({"id": 1, "assets": assets}).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                if not head_only:
                    self.wfile.write(body)
                return

            for prefix in ("/cache/", "/download/"):
                if path.startswith(prefix):
                    name = path[len(prefix):]
                    if "/" in name or not (CACHE_DIR / name).is_file():
                        self.send_error(404)
                        return
                    self.send_response(302)
                    self.send_header("Location", f"{BASE}/cdn/{name}")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return

            if path.startswith("/cdn/"):
                name = path[len("/cdn/"):]
                target = CACHE_DIR / name
                if "/" in name or not target.is_file():
                    self.send_error(404)
                    return
                data = target.read_bytes()
                self.send_response(200)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                if not head_only:
                    self.wfile.write(data)
                return

            self.send_error(404)

        def log_message(self, format, *args):
            sys.stderr.write(f"[fake-cache] {self.address_string()} - {format % args}\n")

    http.server.ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()
  '';
in
pkgs.testers.runNixOSTest {
  name = "vertfx-ota";

  nodes = {
    cache =
      { ... }:
      {
        virtualisation.writableStore = true;
        nix.settings.experimental-features = [ "nix-command" ];
        networking.firewall.allowedTCPPorts = [ 8000 ];
        environment.systemPackages = with pkgs; [
          nix
          python3
        ];
      };

    pi = mkPiModule { commit = commitGen1; };
  };

  testScript =
    { nodes, ... }:
    let
      gen1Toplevel = nodes.pi.system.build.toplevel;
      gen2Toplevel = mkExtraToplevel {
        piNetworkConfig = nodes.pi.system.build.networkConfig;
        piUdevRules = nodes.pi.boot.initrd.services.udev.rules;
        commit = commitGen2;
        broken = false;
      };
      gen3Toplevel = mkExtraToplevel {
        piNetworkConfig = nodes.pi.system.build.networkConfig;
        piUdevRules = nodes.pi.boot.initrd.services.udev.rules;
        commit = commitGen3Broken;
        broken = true;
      };
      gen1Closure = pkgs.closureInfo { rootPaths = [ gen1Toplevel ]; };
      gen23Closure = pkgs.closureInfo {
        rootPaths = [
          gen2Toplevel
          gen3Toplevel
        ];
      };
    in
    ''
      import json

      def wait_for_pi_reboot():
          pi.wait_for_qmp_event(lambda e: e.get("event") == "RESET", timeout=120)
          pi.connected = False
          pi.connect()
          pi.wait_for_unit("multi-user.target")

      cache.start()
      cache.wait_for_unit("multi-user.target")

      # 1. gen2 / gen3 の差分だけを署名し、平らな資産（URL: <nar>）としてキャッシュを作る
      cache.succeed("nix-store --load-db < ${gen23Closure}/registration")
      cache.succeed("mkdir -p /var/lib/fake-cache /tmp/stage/nar")
      cache.succeed(
          "comm -13 <(sort ${gen1Closure}/store-paths) "
          "<(nix path-info -r ${gen2Toplevel} ${gen3Toplevel} | sort -u) > /tmp/delta-paths"
      )
      cache.succeed(
          "nix store sign --key-file ${testCacheKeys}/secret --stdin < /tmp/delta-paths"
      )
      cache.succeed(
          "python3 -c '"
          "from pathlib import Path; "
          "paths = Path(\"${gen1Closure}/store-paths\").read_text().splitlines(); "
          "[Path(f\"/tmp/stage/{Path(p).name.split(\"-\", 1)[0]}.narinfo\").write_text("
          "f\"StorePath: {p}\\nURL: nar/dummy.nar.zst\\nCompression: zstd\\n"
          "NarHash: sha256:0000000000000000000000000000000000000000000000000000\\nNarSize: 1\\n\") "
          "for p in paths if p]'"
      )
      cache.succeed(
          "nix copy --no-check-sigs --to 'file:///tmp/stage?compression=zstd' $(cat /tmp/delta-paths)"
      )
      cache.succeed(
          "python3 -c '"
          "from pathlib import Path; "
          "paths = Path(\"${gen1Closure}/store-paths\").read_text().splitlines(); "
          "[Path(f\"/tmp/stage/{Path(p).name.split(\"-\", 1)[0]}.narinfo\").unlink(missing_ok=True) "
          "for p in paths if p]'"
      )
      cache.succeed(
          "for f in /tmp/stage/*.narinfo; do "
          "  sed 's|^URL: nar/|URL: |' \"$f\" > \"/var/lib/fake-cache/$(basename \"$f\")\"; "
          "done && mv /tmp/stage/nar/* /var/lib/fake-cache/"
      )
      cache.succeed(
          "printf 'StoreDir: /nix/store\\nWantMassQuery: 1\\nPriority: 50\\n' > /var/lib/fake-cache/nix-cache-info"
      )
      cache.succeed(
          "cat > /var/lib/fake-cache/channel-master-${commitGen2}.json <<'EOF'\n"
          + json.dumps({
              "channel": "master",
              "pr_number": None,
              "pr_title": None,
              "commit": "${commitGen2}",
              "toplevel": "${gen2Toplevel}",
              "created_at": "2026-12-14T05:00:00Z",
          })
          + "\nEOF"
      )
      cache.succeed(
          "cat > /var/lib/fake-cache/channel-pr-18-${commitGen3Broken}.json <<'EOF'\n"
          + json.dumps({
              "channel": "pr-18",
              "pr_number": 18,
              "pr_title": "壊れたテスト PR",
              "commit": "${commitGen3Broken}",
              "toplevel": "${gen3Toplevel}",
              "created_at": "2026-12-14T06:00:00Z",
          })
          + "\nEOF"
      )
      cache.succeed(
          "systemd-run --unit=fake-cache ${pkgs.python3}/bin/python3 ${fakeReleaseServer} /var/lib/fake-cache 8000"
      )
      cache.wait_for_open_port(8000)

      # 2. Pi（Gen1）を起動し、初期状態（sshd 停止・SSH 拒否・現在 commit）を確かめる
      pi.start(allow_reboot=True)
      pi.wait_for_unit("vertfx.service")
      pi.wait_for_open_port(8787)

      # Gen1 の /nix/var/nix/profiles/system が存在することを保証する
      pi.succeed(
          "if [ ! -e /nix/var/nix/profiles/system ]; then "
          "  nix-env -p /nix/var/nix/profiles/system --set ${gen1Toplevel}; "
          "fi"
      )

      sys0 = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/system"))
      assert sys0["current_commit"] == "${commitGen1}", sys0
      assert sys0["developer"]["ssh_enabled"] is False, sys0
      assert sys0["ssh"]["available"] is True and sys0["ssh"]["active"] is False, sys0
      assert sys0["hostname"]["available"] is True, sys0
      assert sys0["hostname"]["configured"] == "vertfx", sys0
      assert sys0["hostname"]["active"] == "vertfx", sys0
      pi.fail("systemctl is-active --quiet sshd.service")

      # 2b. ホスト名の初期 mDNS / DNS-SD と変更・バリデーションを確かめる
      pi.wait_for_unit("NetworkManager.service")
      pi.wait_for_unit("avahi-daemon.service")
      pi.wait_for_unit("vertfx-hostname-sync.path")
      pi.wait_until_succeeds("avahi-resolve -n vertfx.local", timeout=20)
      pi.wait_until_succeeds(
          "avahi-browse -rpt _http._tcp | grep -q 'app=vertfx'",
          timeout=20,
      )

      bad_code = pi.succeed(
          "curl -sS -o /tmp/bad-host.json -w '%{http_code}' -X POST "
          "-H 'Content-Type: application/json' "
          "-d '{\"hostname\":\"Bad.Host\"}' http://127.0.0.1:8787/api/system/hostname"
      ).strip()
      assert bad_code == "400", f"expected 400, got {bad_code}"
      pi.fail("test -e /var/lib/vertfx/hostname-state/hostname")

      host_res = json.loads(
          pi.succeed(
              "curl -fsS -X POST -H 'Content-Type: application/json' "
              "-d '{\"hostname\":\"vertfx-1\"}' http://127.0.0.1:8787/api/system/hostname"
          )
      )
      assert host_res["ok"] is True, host_res
      assert host_res["system"]["hostname"]["configured"] == "vertfx-1", host_res
      assert host_res["system"]["hostname"]["active"] == "vertfx-1", host_res
      assert host_res["system"]["hostname"]["error"] is None, host_res
      assert pi.succeed("cat /proc/sys/kernel/hostname").strip() == "vertfx-1"
      pi.wait_until_succeeds("avahi-resolve -n vertfx-1.local", timeout=20)
      pi.wait_until_succeeds(
          "avahi-browse -rpt _http._tcp | grep -q ';vertfx-1;.*8787;.*app=vertfx'",
          timeout=20,
      )

      # 2c. avahi-daemon の再起動に失敗したとき、API が成功を返さず 500 と実カーネル名を返すこと
      pi.succeed("mkdir -p /run/systemd/system/avahi-daemon.service.d")
      pi.succeed(
          "printf '[Service]\\nExecStart=\\nExecStart=/bin/false\\n' "
          "> /run/systemd/system/avahi-daemon.service.d/fail.conf && systemctl daemon-reload"
      )
      fail_code = pi.succeed(
          "curl -sS -o /tmp/fail-host.json -w '%{http_code}' -X POST "
          "-H 'Content-Type: application/json' "
          "-d '{\"hostname\":\"vertfx-err\"}' http://127.0.0.1:8787/api/system/hostname"
      ).strip()
      assert fail_code == "500", f"expected 500, got {fail_code}: {pi.succeed('cat /tmp/fail-host.json')}"
      fail_body = json.loads(pi.succeed("cat /tmp/fail-host.json"))
      assert "Job for" not in fail_body["error"] and "journalctl" not in fail_body["error"], fail_body
      sys_fail = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/system"))
      assert sys_fail["hostname"]["configured"] == "vertfx-err", sys_fail
      assert sys_fail["hostname"]["active"] == "vertfx-err", sys_fail
      assert sys_fail["hostname"]["error"] is not None, sys_fail
      assert pi.succeed("cat /proc/sys/kernel/hostname").strip() == "vertfx-err"

      # avahi を復旧すると、もう一度「変更」を押さなくてもエラー表示が消えること
      pi.succeed("rm -rf /run/systemd/system/avahi-daemon.service.d && systemctl daemon-reload")
      pi.succeed("systemctl reset-failed avahi-daemon.service || true")
      pi.succeed("systemctl start avahi-daemon.service")
      pi.wait_until_succeeds(
          "curl -fsS http://127.0.0.1:8787/api/system | jq -e '.hostname.error == null'",
          timeout=20,
      )

      # 2d. 短時間に 6 回以上続けて名前を変えても start-limit で反映が止まらないこと
      for i in range(1, 8):
          target = f"vertfx-r{i}"
          res = json.loads(
              pi.succeed(
                  "curl -fsS -X POST -H 'Content-Type: application/json' "
                  f"-d '{{\"hostname\":\"{target}\"}}' http://127.0.0.1:8787/api/system/hostname"
              )
          )
          assert res["ok"] is True, (i, res)
          assert res["system"]["hostname"]["configured"] == target, (i, res)
          assert res["system"]["hostname"]["active"] == target, (i, res)
          assert res["system"]["hostname"]["error"] is None, (i, res)
      pi.succeed("systemctl is-active --quiet vertfx-hostname-sync.path")
      pi.succeed("systemctl is-active --quiet avahi-daemon.service")
      pi.wait_until_succeeds("avahi-resolve -n vertfx-r7.local", timeout=20)

      # 後続の更新・再起動テストのため vertfx-1 へ戻して正常化を確認する
      host_recover = json.loads(
          pi.succeed(
              "curl -fsS -X POST -H 'Content-Type: application/json' "
              "-d '{\"hostname\":\"vertfx-1\"}' http://127.0.0.1:8787/api/system/hostname"
          )
      )
      assert host_recover["ok"] is True, host_recover
      assert host_recover["system"]["hostname"]["active"] == "vertfx-1", host_recover
      assert host_recover["system"]["hostname"]["error"] is None, host_recover
      pi.wait_until_succeeds("avahi-resolve -n vertfx-1.local", timeout=20)

      # 3. 開発者モード API で sshd の起動・停止と設定保存を確かめる
      pi.copy_from_host("${testSshKey}/id_ed25519", "/tmp/test_ssh_key")
      pi.succeed("chmod 0600 /tmp/test_ssh_key")
      sys_ssh_on = json.loads(
          pi.succeed(
              "curl -fsS -X POST -H 'Content-Type: application/json' "
              "-d '{\"ssh_enabled\":true,\"metrics\":true}' http://127.0.0.1:8787/api/system/settings"
          )
      )
      assert sys_ssh_on["developer"]["ssh_enabled"] is True, sys_ssh_on
      assert sys_ssh_on["developer"]["metrics"] is True, sys_ssh_on
      assert sys_ssh_on["ssh"]["active"] is True, sys_ssh_on
      pi.succeed("ssh -i /tmp/test_ssh_key -o StrictHostKeyChecking=no -o PasswordAuthentication=no root@127.0.0.1 true")

      sys_ssh_off = json.loads(
          pi.succeed(
              "curl -fsS -X POST -H 'Content-Type: application/json' "
              "-d '{\"ssh_enabled\":false}' http://127.0.0.1:8787/api/system/settings"
          )
      )
      assert sys_ssh_off["ssh"]["active"] is False, sys_ssh_off
      pi.fail("systemctl is-active --quiet sshd.service")

      # 再起動後も残るように再度 ssh_enabled=true に戻しておく
      pi.succeed(
          "curl -fsS -X POST -H 'Content-Type: application/json' "
          "-d '{\"ssh_enabled\":true}' http://127.0.0.1:8787/api/system/settings >/dev/null"
      )

      # 4. /boot/firmware（FAT 区画）が無いときは更新が失敗し、元のまま動き続けることを確かめる
      checked = json.loads(pi.succeed("curl -fsS -X POST http://127.0.0.1:8787/api/system/update/check"))
      channels = {c["id"]: c for c in checked["update"]["channels"]}
      assert "master" in channels and "pr-18" in channels, checked
      assert channels["master"]["commit"] == "${commitGen2}", channels
      assert channels["pr-18"]["label"] == "PR #18: 壊れたテスト PR", channels

      apply_res = json.loads(
          pi.succeed(
              "curl -fsS -X POST -H 'Content-Type: application/json' "
              "-d " + repr(json.dumps({
                  "channel": "master",
                  "commit": "${commitGen2}",
                  "toplevel": "${gen2Toplevel}",
              })) + " http://127.0.0.1:8787/api/system/update/apply"
          )
      )
      assert apply_res["system"]["update"]["status"]["state"] == "running", apply_res
      pi.wait_until_succeeds(
          "curl -fsS http://127.0.0.1:8787/api/system | jq -e '.update.status.state == \"failed\"'",
          timeout=30,
      )
      failed_st = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/system"))
      assert failed_st["update"]["status"]["stage"] == "checking_boot", failed_st
      assert "/boot/firmware" in (failed_st["update"]["status"]["error"] or ""), failed_st
      assert pi.succeed("readlink -f /run/current-system").strip() == "${gen1Toplevel}"

      # 5. /dev/vdb を FIRMWARE (vfat) として準備し、Gen2 へ更新して再起動できることを確かめる
      pi.succeed("mkfs.vfat -n FIRMWARE /dev/vdb && udevadm trigger --action=add /dev/vdb && udevadm settle && mkdir -p /boot/firmware")
      pi.succeed("systemctl reset-failed boot-firmware.mount boot-firmware.automount || true")
      pi.succeed("systemctl restart boot-firmware.automount")
      pi.succeed("ls /boot/firmware >/dev/null && findmnt -n -M /boot/firmware -o FSTYPE | grep -q vfat")

      apply_res = json.loads(
          pi.succeed(
              "curl -fsS -X POST -H 'Content-Type: application/json' "
              "-d " + repr(json.dumps({
                  "channel": "master",
                  "commit": "${commitGen2}",
                  "toplevel": "${gen2Toplevel}",
              })) + " http://127.0.0.1:8787/api/system/update/apply"
          )
      )
      assert apply_res["system"]["update"]["status"]["state"] == "running", apply_res
      wait_for_pi_reboot()
      pi.wait_for_unit("vertfx.service")
      pi.wait_for_open_port(8787)

      # Gen2 へ切り替わり、起動確認が確定し、開発者モード設定（metrics / ssh_enabled）とホスト名が残っていること
      assert pi.succeed("readlink -f /run/current-system").strip() == "${gen2Toplevel}"
      pi.wait_until_succeeds("test ! -e /var/lib/vertfx-ota/pending.json", timeout=30)
      sys2 = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/system"))
      assert sys2["current_commit"] == "${commitGen2}", sys2
      assert sys2["developer"]["metrics"] is True, sys2
      assert sys2["developer"]["ssh_enabled"] is True, sys2
      assert sys2["hostname"]["configured"] == "vertfx-1", sys2
      assert sys2["hostname"]["active"] == "vertfx-1", sys2
      assert sys2["hostname"]["error"] is None, sys2
      assert pi.succeed("cat /proc/sys/kernel/hostname").strip() == "vertfx-1"
      pi.wait_until_succeeds("avahi-resolve -n vertfx-1.local", timeout=20)
      pi.wait_for_unit("sshd.service")
      assert sys2["ssh"]["active"] is True, sys2

      # 6. 壊れた PR チャンネル（Gen3）へ更新し、HTTP 無応答で Gen2 へ自動ロールバックすることを確かめる
      pi.succeed(
          "curl -fsS -X POST -H 'Content-Type: application/json' "
          "-d '{\"channel\":\"pr-18\"}' http://127.0.0.1:8787/api/system/settings >/dev/null"
      )
      pi.succeed(
          "curl -fsS -X POST -H 'Content-Type: application/json' "
          "-d " + repr(json.dumps({
              "channel": "pr-18",
              "commit": "${commitGen3Broken}",
              "toplevel": "${gen3Toplevel}",
          })) + " http://127.0.0.1:8787/api/system/update/apply >/dev/null"
      )
      # 1 回目の再起動で Gen3 へ入り、15 秒タイムアウト後に自動で 2 回目の再起動で Gen2 へ戻る
      wait_for_pi_reboot()
      assert pi.succeed("readlink -f /run/current-system").strip() == "${gen3Toplevel}"
      wait_for_pi_reboot()
      pi.wait_for_unit("vertfx.service")
      pi.wait_for_open_port(8787)

      assert pi.succeed("readlink -f /run/current-system").strip() == "${gen2Toplevel}"
      sys_rb = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/system"))
      assert sys_rb["current_commit"] == "${commitGen2}", sys_rb
      assert sys_rb["update"]["rollback"] is not None, sys_rb
      assert sys_rb["update"]["rollback"]["from_commit"] == "${commitGen3Broken}", sys_rb
      assert sys_rb["update"]["rollback"]["to_commit"] == "${commitGen2}", sys_rb
      assert sys_rb["hostname"]["configured"] == "vertfx-1", sys_rb
      assert sys_rb["hostname"]["active"] == "vertfx-1", sys_rb
      assert pi.succeed("cat /proc/sys/kernel/hostname").strip() == "vertfx-1"
      pi.wait_until_succeeds("avahi-resolve -n vertfx-1.local", timeout=20)

      # ロールバック通知を消去できること
      pi.succeed("curl -fsS -X POST http://127.0.0.1:8787/api/system/rollback/dismiss >/dev/null")
      sys_after = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/system"))
      assert sys_after["update"]["rollback"] is None, sys_after

      # 7. 電源オフ API から systemd.paths 経由でシャットダウンし、再起動後は idle に戻ることを確かめる
      pi.wait_for_unit("vertfx-poweroff.path")
      pwr_res = json.loads(
          pi.succeed(
              "curl -fsS -X POST -H 'Content-Type: application/json' "
              "-d '{}' http://127.0.0.1:8787/api/system/poweroff"
          )
      )
      assert pwr_res["ok"] is True, pwr_res
      assert pwr_res["system"]["poweroff"]["available"] is True, pwr_res
      assert pwr_res["system"]["poweroff"]["state"] == "shutting_down", pwr_res

      pi.wait_for_shutdown()

      pi.start(allow_reboot=True)
      pi.wait_for_unit("vertfx.service")
      pi.wait_for_open_port(8787)

      pi.fail("test -e /var/lib/vertfx/poweroff-request/request.json")
      pi.fail("test -e /run/vertfx-system/poweroff-status.json")
      sys_booted = json.loads(pi.succeed("curl -fsS http://127.0.0.1:8787/api/system"))
      assert sys_booted["poweroff"]["available"] is True, sys_booted
      assert sys_booted["poweroff"]["state"] == "idle", sys_booted
      assert sys_booted["hostname"]["configured"] == "vertfx-1", sys_booted
      assert sys_booted["hostname"]["active"] == "vertfx-1", sys_booted
      assert sys_booted["hostname"]["error"] is None, sys_booted
      pi.wait_for_unit("NetworkManager.service")
      assert pi.succeed("cat /proc/sys/kernel/hostname").strip() == "vertfx-1"
      pi.wait_until_succeeds("avahi-resolve -n vertfx-1.local", timeout=20)
      # NetworkManager 起動後もカーネル名が変わらず、tty2 QR 用の URL も vertfx-1.local を指すこと
      pi.copy_from_host("${./vertfx-tty-display.sh}", "/tmp/vertfx-tty-display.sh")
      qr_screen = pi.succeed(
          "bash /tmp/vertfx-tty-display.sh --connected HomeWiFi 10.42.0.50 \"$(cat /proc/sys/kernel/hostname)\""
      )
      assert "http://vertfx-1.local:8787" in qr_screen, qr_screen
    '';
}
