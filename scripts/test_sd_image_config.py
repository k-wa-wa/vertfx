#!/usr/bin/env python3
"""`scripts/sd_image_config.py` の自動テスト（Linux 上で ext4 イメージと擬似 diskutil を検証）。"""

from __future__ import annotations

import os
import plistlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

import sd_image_config as cfg  # noqa: E402


def build_mbr_image_with_ext4(out_img: Path, ext4_img: Path, start_lba: int = 2048) -> None:
    """MBR 先頭 + 1 つの Linux(0x83) ext4 区画を持つディスクイメージを作る。"""
    ext4_size = ext4_img.stat().st_size
    sectors = (ext4_size + 511) // 512
    mbr = bytearray(512)
    entry = bytearray(16)
    entry[4] = 0x83  # Linux
    struct.pack_into("<II", entry, 8, start_lba, sectors)
    mbr[446:462] = entry
    mbr[510:512] = b"\x55\xaa"

    with out_img.open("wb") as f:
        f.write(mbr)
        f.seek(start_lba * 512)
        with ext4_img.open("rb") as src:
            shutil.copyfileobj(src, f)


def read_from_ext4(part_path: Path, remote_path: str, tmp_dir: Path) -> tuple[bytes, int, int, int]:
    dump_path = tmp_dir / "readback"
    if dump_path.exists():
        dump_path.unlink()
    cmd_file = tmp_dir / "readback.cmd"
    cmd_file.write_text(f'dump "{remote_path}" "{dump_path}"\n', encoding="utf-8")
    subprocess.run(["debugfs", "-f", str(cmd_file), str(part_path)], check=True, capture_output=True)
    stat_out = subprocess.run(
        ["debugfs", "-R", f"stat {remote_path}", str(part_path)],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    m_mode = re.search(r"Mode:\s*0([0-7]+)", stat_out)
    m_uid = re.search(r"User:\s*(\d+)", stat_out)
    m_gid = re.search(r"Group:\s*(\d+)", stat_out)
    assert m_mode and m_uid and m_gid, stat_out
    return dump_path.read_bytes(), int(m_mode.group(1), 8) & 0o7777, int(m_uid.group(1)), int(m_gid.group(1))


class TestSdImageConfig(unittest.TestCase):
    def test_validations_match_rust_rules(self) -> None:
        self.assertEqual(cfg.validate_ssid("  HomeWiFi  "), "HomeWiFi")
        self.assertEqual(cfg.validate_ssid("家のWi-Fi"), "家のWi-Fi")
        with self.assertRaises(ValueError):
            cfg.validate_ssid("")
        with self.assertRaises(ValueError):
            cfg.validate_ssid("a" * 33)
        with self.assertRaises(ValueError):
            cfg.validate_ssid("あ" * 11)  # 33 bytes
        with self.assertRaises(ValueError):
            cfg.validate_ssid("bad\nssid")

        cfg.validate_password("")
        cfg.validate_password("12345678")
        cfg.validate_password("a" * 64)
        with self.assertRaises(ValueError):
            cfg.validate_password("short")
        with self.assertRaises(ValueError):
            cfg.validate_password("a" * 64 + "z")
        with self.assertRaises(ValueError):
            cfg.validate_password("goodpass\n")

        self.assertEqual(cfg.validate_hostname("vertfx-studio-1"), "vertfx-studio-1")
        for bad in ["", "vertfx.local", "Vertfx", "-lead", "trail-", "localhost", "a" * 64]:
            with self.assertRaises(ValueError, msg=bad):
                cfg.validate_hostname(bad)

    def test_nmconnection_escapes_special_chars_and_japanese(self) -> None:
        fname, data = cfg.build_nmconnection(
            ssid="家の\\Wi-Fi;1",
            password="  pass\\word\t=1;2",
            hidden=True,
            profile_uuid="11111111-2222-4333-8444-555555555555",
        )
        text = data.decode("utf-8")
        self.assertTrue(fname.endswith(".nmconnection"))
        self.assertNotIn("\\", fname)
        self.assertNotIn(";", fname)
        # NetworkManager 1.56.0 の規則に合わせ、SSID の ';' は '\;' にしてから GKeyFile エスケープする
        self.assertIn("id=vertfx-家の\\\\Wi-Fi;1\n", text)
        self.assertIn("ssid=家の\\\\Wi-Fi\\\\;1\n", text)
        self.assertIn("hidden=true\n", text)
        self.assertIn(r"psk=\s\spass\\word\t=1;2" + "\n", text)
        self.assertIn("uuid=11111111-2222-4333-8444-555555555555\n", text)

        # nmcli --offline で確認したエッジケース（`65;66;67;` と `a\;b`）
        _, dec_data = cfg.build_nmconnection(ssid="65;66;67;", password="", hidden=False)
        self.assertIn("ssid=65\\\\;66\\\\;67\\\\;\n", dec_data.decode("utf-8"))
        _, bs_semi = cfg.build_nmconnection(ssid=r"a\;b", password="", hidden=False)
        self.assertIn(r"ssid=a\\\\;b" + "\n", bs_semi.decode("utf-8"))

        # オープンネットワークでは wifi-security を書かない
        _, open_data = cfg.build_nmconnection(ssid="CafeFree", password="", hidden=False)
        self.assertNotIn("[wifi-security]", open_data.decode("utf-8"))
        self.assertNotIn("hidden=true", open_data.decode("utf-8"))

    def test_flash_script_braces_variables_before_non_ascii(self) -> None:
        """macOS の bash 3.2 は `$VAR（` の全角文字まで変数名として読み、未定義変数で止まる。"""
        script = Path(__file__).with_name("flash_sd.sh").read_text(encoding="utf-8")
        bad = [
            line
            for line in script.splitlines()
            if not line.lstrip().startswith("#")
            and re.search(r"\$[A-Za-z_][A-Za-z0-9_]*[^\x00-\x7f]", line)
        ]
        self.assertEqual(bad, [])

    def test_diskutil_filter_excludes_internal_and_virtual_disks(self) -> None:
        list_plist = plistlib.dumps(
            {"WholeDisks": ["disk0", "disk1", "disk2", "disk4", "disk4s1", "disk5"]}
        )
        info_map = {
            "disk0": plistlib.dumps(
                {"Internal": True, "VirtualOrPhysical": "Physical", "TotalSize": 500_000_000_000, "MediaName": "APPLE SSD"}
            ),
            "disk1": plistlib.dumps(
                {"Internal": False, "VirtualOrPhysical": "Virtual", "TotalSize": 100_000_000, "MediaName": "Disk Image"}
            ),
            "disk2": plistlib.dumps(
                {"Internal": True, "TotalSize": 256_000_000_000, "MediaName": "Internal Data"}
            ),
            "disk4": plistlib.dumps(
                {
                    "Internal": False,
                    "VirtualOrPhysical": "Physical",
                    "WholeDisk": True,
                    "TotalSize": 64_000_000_000,
                    "MediaName": "SD Card Reader",
                    "BusProtocol": "USB",
                }
            ),
            "disk5": plistlib.dumps(
                {"Internal": False, "VirtualOrPhysical": "Physical", "TotalSize": 0, "MediaName": "Empty Reader"}
            ),
        }
        disks = cfg.filter_external_physical_disks(list_plist, info_map)
        self.assertEqual([d["id"] for d in disks], ["disk4"])
        self.assertEqual(disks[0]["name"], "SD Card Reader")

        # 書き込み直前の再照合（同じディスクなら成功、差し替わり・内蔵なら失敗）
        cfg.verify_disk_matches(info_map["disk4"], "disk4", "SD Card Reader", 64_000_000_000)
        with self.assertRaises(RuntimeError):
            cfg.verify_disk_matches(info_map["disk4"], "disk4", "Other Card", 64_000_000_000)
        with self.assertRaises(RuntimeError):
            cfg.verify_disk_matches(info_map["disk4"], "disk4", "SD Card Reader", 32_000_000_000)
        with self.assertRaises(RuntimeError):
            cfg.verify_disk_matches(info_map["disk0"], "disk0", "APPLE SSD", 500_000_000_000)

    def test_inject_writes_and_verifies_ext4_in_mbr_image(self) -> None:
        missing = [t for t in ("mkfs.ext4", "debugfs", "e2fsck") if not shutil.which(t)]
        if missing:
            msg = f"e2fsprogs が不足しています: {', '.join(missing)}"
            if os.environ.get("VERTFX_REQUIRE_E2FSPROGS") == "1":
                self.fail(msg)
            self.skipTest(msg)

        with tempfile.TemporaryDirectory(prefix="vertfx-sd-test-") as td:
            root = Path(td)
            ext4_img = root / "rootfs.ext4"
            with ext4_img.open("wb") as f:
                f.truncate(16 * 1024 * 1024)
            subprocess.run(
                ["mkfs.ext4", "-q", "-L", "NIXOS_SD", str(ext4_img)],
                check=True,
            )
            # 既存の /var/lib/vertfx を uid=999, gid=998 で作っておく（所有者継承を検証）
            prep_cmd = root / "prep.cmd"
            prep_cmd.write_text(
                "\n".join(
                    [
                        "mkdir /var",
                        "mkdir /var/lib",
                        "mkdir /var/lib/vertfx",
                        'set_inode_field "/var/lib/vertfx" uid 999',
                        'set_inode_field "/var/lib/vertfx" gid 998',
                    ]
                )
                + "\n",
                encoding="utf-8",
            )
            subprocess.run(["debugfs", "-w", "-f", str(prep_cmd), str(ext4_img)], check=True, capture_output=True)

            disk_img = root / "sd.img"
            build_mbr_image_with_ext4(disk_img, ext4_img)

            # パスワード入りで注入（標準入力経由）
            secret = "s3cr3t!Pass;\\家"
            payload = ("vertfx-live\x00家のWi-Fi;1\x00" + secret + "\x001").encode("utf-8")
            proc = subprocess.run(
                [sys.executable, str(SCRIPT_DIR / "sd_image_config.py"), "inject", "--image", str(disk_img)],
                input=payload,
                capture_output=True,
                check=True,
            )
            # パスワードが stdout / stderr に出ていないことを確認
            self.assertNotIn(secret, proc.stdout.decode("utf-8"))
            self.assertNotIn(secret, proc.stderr.decode("utf-8"))

            offset, length, label = cfg.find_ext4_partition(disk_img)
            self.assertEqual(label, "NIXOS_SD")
            extracted = root / "after.ext4"
            cfg._copy_range(disk_img, extracted, offset, length)

            # hostname の検証
            host_bytes, host_mode, host_uid, host_gid = read_from_ext4(
                extracted, "/var/lib/vertfx/hostname-state/hostname", root
            )
            self.assertEqual(host_bytes, b"vertfx-live\n")
            self.assertEqual(host_mode, 0o644)
            self.assertEqual((host_uid, host_gid), (999, 998))

            # .nmconnection の検証
            nm_fname = cfg.nmconnection_filename("家のWi-Fi;1")
            nm_bytes, nm_mode, nm_uid, nm_gid = read_from_ext4(
                extracted, f"/etc/NetworkManager/system-connections/{nm_fname}", root
            )
            nm_text = nm_bytes.decode("utf-8")
            self.assertEqual(nm_mode, 0o600)
            self.assertEqual((nm_uid, nm_gid), (0, 0))
            self.assertIn("ssid=家のWi-Fi\\\\;1\n", nm_text)
            self.assertIn("hidden=true\n", nm_text)
            self.assertIn("psk=s3cr3t!Pass;\\\\家\n", nm_text)

            # e2fsck -fn がクリーンであること
            fsck = subprocess.run(["e2fsck", "-fn", str(extracted)], capture_output=True, text=True)
            self.assertEqual(fsck.returncode, 0, fsck.stdout + fsck.stderr)

    def test_inject_uses_tmp_dir_and_cleans_up_on_sigterm(self) -> None:
        if not shutil.which("mkfs.ext4") or not shutil.which("debugfs") or not shutil.which("e2fsck"):
            if os.environ.get("VERTFX_REQUIRE_E2FSPROGS") == "1":
                self.fail("e2fsprogs が不足しています")
            self.skipTest("e2fsprogs が無い環境")

        import signal
        import time

        with tempfile.TemporaryDirectory(prefix="vertfx-sd-sig-") as td:
            root = Path(td)
            ext4_img = root / "rootfs.ext4"
            with ext4_img.open("wb") as f:
                f.truncate(64 * 1024 * 1024)
            subprocess.run(["mkfs.ext4", "-q", "-L", "NIXOS_SD", str(ext4_img)], check=True)
            disk_img = root / "sd.img"
            build_mbr_image_with_ext4(disk_img, ext4_img)

            tmp_parent = root / "work"
            tmp_parent.mkdir(mode=0o700)
            # debugfs を遅くして注入中に SIGTERM を送れるようにする
            slow_debugfs = root / "slow_debugfs.sh"
            slow_debugfs.write_text("#!/bin/sh\nsleep 5\nexec debugfs \"$@\"\n", encoding="utf-8")
            slow_debugfs.chmod(0o755)

            payload = b"vertfx-sig\x00MyNet\x00VerySecretPass!\x000"
            proc = subprocess.Popen(
                [
                    sys.executable,
                    str(SCRIPT_DIR / "sd_image_config.py"),
                    "inject",
                    "--image",
                    str(disk_img),
                    "--debugfs",
                    str(slow_debugfs),
                    "--tmp-dir",
                    str(tmp_parent),
                ],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
            )
            assert proc.stdin is not None
            proc.stdin.write(payload)
            proc.stdin.close()

            # tmp_parent の下に一時ディレクトリが作られたのを待って SIGTERM を送る
            deadline = time.time() + 5.0
            while time.time() < deadline and not list(tmp_parent.iterdir()):
                time.sleep(0.05)
            self.assertTrue(list(tmp_parent.iterdir()), "一時ディレクトリが作られていない")
            proc.send_signal(signal.SIGTERM)
            proc.wait(timeout=5)
            if proc.stdout is not None:
                proc.stdout.close()
            if proc.stderr is not None:
                proc.stderr.close()
            self.assertEqual(list(tmp_parent.iterdir()), [], "SIGTERM 後に一時ファイルが残っている")


if __name__ == "__main__":
    unittest.main()
