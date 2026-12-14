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
        ./kiosk.nix
      ];

      _module.args = {
        inherit vertfx;
      };

      # Pi 5 実機と同じユーザー・コア・GPU 前提に合わせる
      users.mutableUsers = false;
      users.allowNoPasswordLogin = true;
      services.getty.autologinUser = lib.mkForce null;

      virtualisation = {
        cores = 4;
        memorySize = 2048;
        qemu.options = [
          "-vga none"
          "-device virtio-gpu-pci"
        ];
      };
    };

  testScript = ''
    pi.start()
    pi.wait_for_unit("vertfx.service")
    pi.wait_for_open_port(8787)
    pi.wait_for_unit("vertfx-tty.service")
    pi.wait_for_unit("cage-tty1.service")

    # Wayland ソケットと Chromium キオスクプロセスの起動を確かめる
    kiosk_uid = pi.succeed("id -u kiosk").strip()
    pi.wait_for_file(f"/run/user/{kiosk_uid}/wayland-0.lock")
    pi.wait_until_succeeds("pgrep -u kiosk -x chromium", timeout=60)
    cmdline = pi.succeed("tr '\\0' ' ' < /proc/$(pgrep -u kiosk -x chromium | head -n1)/cmdline")
    assert "--kiosk" in cmdline, f"missing --kiosk in {cmdline}"
    assert "--ozone-platform=wayland" in cmdline, f"missing --ozone-platform=wayland in {cmdline}"
    assert "http://localhost:8787" in cmdline, f"missing URL in {cmdline}"

    # キオスクの日本語表示に使う CJK フォントが既定の sans-serif になっていることを確かめる
    sans = pi.succeed("${pkgs.fontconfig.bin}/bin/fc-match -f '%{family}' 'sans-serif:lang=ja'")
    assert "Noto Sans CJK JP" in sans, f"unexpected sans-serif font: {sans}"

    # vertfx-tty が tty2 に移っていることを確かめる
    tty_path = pi.succeed("systemctl show -p TTYPath --value vertfx-tty.service").strip()
    assert tty_path == "/dev/tty2", f"expected /dev/tty2, got {tty_path}"

    # vertfx が vertfx.slice にいて cpuset が 2-3、それ以外が 0-1 であることを確かめる
    vertfx_slice = pi.succeed("systemctl show -p Slice --value vertfx.service").strip()
    assert vertfx_slice == "vertfx.slice", f"expected vertfx.slice, got {vertfx_slice}"

    vertfx_cpus = pi.succeed("cat /sys/fs/cgroup/vertfx.slice/cpuset.cpus.effective").strip()
    assert vertfx_cpus == "2-3", f"expected vertfx.slice cpuset 2-3, got {vertfx_cpus}"

    system_cpus = pi.succeed("cat /sys/fs/cgroup/system.slice/cpuset.cpus.effective").strip()
    assert system_cpus == "0-1", f"expected system.slice cpuset 0-1, got {system_cpus}"

    user_cpus = pi.succeed("cat /sys/fs/cgroup/user.slice/cpuset.cpus.effective").strip()
    assert user_cpus == "0-1", f"expected user.slice cpuset 0-1, got {user_cpus}"

    init_cpus = pi.succeed("cat /sys/fs/cgroup/init.scope/cpuset.cpus.effective").strip()
    assert init_cpus == "0-1", f"expected init.scope cpuset 0-1, got {init_cpus}"

    vertfx_pid = pi.succeed("systemctl show -p MainPID --value vertfx.service").strip()
    vertfx_allowed = pi.succeed(f"awk '/^Cpus_allowed_list:/ {{print $2}}' /proc/{vertfx_pid}/status").strip()
    assert vertfx_allowed == "2-3", f"expected vertfx Cpus_allowed_list 2-3, got {vertfx_allowed}"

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
  '';
}
