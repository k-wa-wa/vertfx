#!/usr/bin/env python3
"""SD イメージへの Wi-Fi / ホスト名設定の検証・生成・書き込みを行う補助スクリプト。

標準ライブラリのみを使い、macOS と Linux の双方で動く。
パスワードはコマンドライン引数・標準出力・エラーメッセージに一切出さない。
"""

from __future__ import annotations

import argparse
import hashlib
import os
import plistlib
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path
from typing import Any

SECTOR_SIZE = 512
EXT4_SUPER_OFFSET = 0x400
EXT4_MAGIC_OFFSET = 0x438
EXT4_MAGIC = 0xEF53
EXT4_LABEL_OFFSET = 0x478
EXT4_LABEL_LEN = 16
GPT_LINUX_FS_GUID = "0fc63daf-8483-4772-8e79-3d69d8477de4"


def _is_rust_control(ch: str) -> bool:
    code = ord(ch)
    return code <= 0x1F or (0x7F <= code <= 0x9F)


def validate_ssid(raw: str) -> str:
    """`src/wifi/mod.rs::validate_ssid` と同じ規則で SSID を検証する。"""
    trimmed = raw.strip()
    if not trimmed:
        raise ValueError("SSID を入力してください")
    if len(trimmed.encode("utf-8")) > 32:
        raise ValueError("SSID は 32 バイト以内で入力してください")
    if any(_is_rust_control(c) for c in trimmed):
        raise ValueError("SSID に制御文字は使えません")
    return trimmed


def validate_password(raw: str) -> None:
    """`src/wifi/mod.rs::validate_password` と同じ規則でパスワードを検証する。"""
    if not raw:
        return
    if any(c in ("\n", "\r", "\0") for c in raw):
        raise ValueError("パスワードに改行や制御文字は使えません")
    byte_len = len(raw.encode("utf-8"))
    is_64_hex = len(raw) == 64 and all(c in "0123456789abcdefABCDEF" for c in raw)
    if not (8 <= byte_len <= 63) and not is_64_hex:
        raise ValueError(
            "パスワードは 8〜63 文字で入力してください（公開ネットワークの場合は空欄）"
        )


def validate_hostname(raw: str) -> str:
    """`src/system/hostname.rs::validate_hostname` と同じ規則でホスト名を検証する。"""
    trimmed = raw.strip()
    if not trimmed:
        raise ValueError("ホスト名を入力してください")
    if "." in trimmed:
        raise ValueError(".local などのドット（.）は付けず、名前だけを入力してください")
    if len(trimmed) > 63:
        raise ValueError("ホスト名は 63 文字以内で入力してください")
    if trimmed.startswith("-") or trimmed.endswith("-"):
        raise ValueError("先頭と末尾にハイフン（-）は使えません")
    if not all(
        ("a" <= c <= "z") or ("0" <= c <= "9") or c == "-" for c in trimmed
    ):
        raise ValueError("英小文字（a-z）・数字（0-9）・ハイフン（-）のみ使えます")
    if trimmed == "localhost":
        raise ValueError("localhost はホスト名として指定できません")
    return trimmed


def escape_gkeyfile_value(value: str) -> str:
    """GLib GKeyFile（NetworkManager `.nmconnection`）の単一文字列値をエスケープする。"""
    out: list[str] = []
    leading_space = True
    for ch in value:
        if leading_space and ch == " ":
            out.append(r"\s")
            continue
        leading_space = False
        if ch == "\\":
            out.append(r"\\")
        elif ch == "\t":
            out.append(r"\t")
        elif ch == "\n":
            out.append(r"\n")
        elif ch == "\r":
            out.append(r"\r")
        else:
            out.append(ch)
    return "".join(out)


def escape_nm_ssid(value: str) -> str:
    """NetworkManager の `[wifi] ssid=` 向けに `;` をエスケープしてから GKeyFile エスケープする。"""
    return escape_gkeyfile_value(value.replace(";", r"\;"))


def nmconnection_filename(ssid: str) -> str:
    """SSID から安全な `.nmconnection` ファイル名を生成する（衝突回避にハッシュ付き）。"""
    slug = re.sub(r"[^A-Za-z0-9_-]+", "_", ssid).strip("_")[:40]
    digest = hashlib.sha256(ssid.encode("utf-8")).hexdigest()[:8]
    if slug:
        return f"vertfx-{slug}-{digest}.nmconnection"
    return f"vertfx-{digest}.nmconnection"


def build_nmconnection(
    ssid: str,
    password: str,
    hidden: bool = False,
    iface: str = "wlan0",
    profile_uuid: str | None = None,
) -> tuple[str, bytes]:
    """`src/wifi` が作成するものと同等の NetworkManager プロファイル内容を返す。"""
    clean_ssid = validate_ssid(ssid)
    validate_password(password)
    con_id = "vertfx-" + "".join("_" if _is_rust_control(c) else c for c in clean_ssid)
    uid = profile_uuid or str(uuid.uuid4())

    lines = [
        "[connection]",
        f"id={escape_gkeyfile_value(con_id)}",
        f"uuid={uid}",
        "type=wifi",
        f"interface-name={escape_gkeyfile_value(iface)}",
        "autoconnect=true",
        "",
        "[wifi]",
        "mode=infrastructure",
        f"ssid={escape_nm_ssid(clean_ssid)}",
    ]
    if hidden:
        lines.append("hidden=true")
    lines.append("")

    if password:
        lines.extend(
            [
                "[wifi-security]",
                "key-mgmt=wpa-psk",
                f"psk={escape_gkeyfile_value(password)}",
                "",
            ]
        )

    lines.extend(
        [
            "[ipv4]",
            "method=auto",
            "",
            "[ipv6]",
            "method=auto",
            "",
            "[proxy]",
            "",
        ]
    )
    return nmconnection_filename(clean_ssid), "\n".join(lines).encode("utf-8")


def filter_external_physical_disks(
    list_plist_bytes: bytes,
    info_plists: dict[str, bytes],
) -> list[dict[str, Any]]:
    """`diskutil list -plist external physical` と各 `info -plist` から安全な候補だけを返す。"""
    data = plistlib.loads(list_plist_bytes)
    whole_disks = data.get("WholeDisks") or []
    candidates: list[dict[str, Any]] = []

    for dev_id in whole_disks:
        if not isinstance(dev_id, str) or not re.fullmatch(r"disk\d+", dev_id):
            continue
        raw_info = info_plists.get(dev_id)
        if not raw_info:
            continue
        info = plistlib.loads(raw_info)
        # 内蔵・仮想・パーティション・サイズ 0 のディスクは確実に除外する
        if info.get("Internal") is True:
            continue
        if info.get("Internal") is not False:
            continue
        if info.get("VirtualOrPhysical") == "Virtual":
            continue
        if info.get("WholeDisk") is False:
            continue
        size = int(info.get("TotalSize") or info.get("Size") or 0)
        if size <= 0:
            continue
        name = (
            info.get("MediaName")
            or info.get("IORegistryEntryName")
            or dev_id
        )
        protocol = info.get("BusProtocol") or ""
        candidates.append(
            {
                "id": dev_id,
                "size": size,
                "name": str(name).strip(),
                "protocol": str(protocol).strip(),
            }
        )
    return candidates


def verify_disk_matches(
    info_plist_bytes: bytes,
    dev_id: str,
    expected_name: str,
    expected_size: int,
) -> None:
    """書き込み直前にディスクが外付け物理ディスクで選択時と同一かを検証する。"""
    if not re.fullmatch(r"disk\d+", dev_id):
        raise ValueError(f"ディスク識別子が不正です: {dev_id}")
    info = plistlib.loads(info_plist_bytes)
    if info.get("Internal") is not False:
        raise RuntimeError(f"/dev/{dev_id} は外付けディスクではありません")
    if info.get("VirtualOrPhysical") == "Virtual":
        raise RuntimeError(f"/dev/{dev_id} は物理ディスクではありません")
    if info.get("WholeDisk") is False:
        raise RuntimeError(f"/dev/{dev_id} はディスク全体ではありません")
    actual_size = int(info.get("TotalSize") or info.get("Size") or 0)
    actual_name = str(
        info.get("MediaName") or info.get("IORegistryEntryName") or dev_id
    ).strip()
    if actual_size != expected_size or actual_name != expected_name:
        raise RuntimeError(
            f"/dev/{dev_id} が選択時と変わっています（現在: {actual_name}, {format_size(actual_size)}）"
        )


def format_size(size_bytes: int) -> str:
    units = ["B", "KB", "MB", "GB", "TB"]
    val = float(size_bytes)
    for unit in units:
        if val < 1000.0 or unit == units[-1]:
            return f"{val:.1f} {unit}" if unit != "B" else f"{int(val)} B"
        val /= 1000.0
    return f"{size_bytes} B"


def _read_ext4_label(f, part_offset: int) -> str | None:
    f.seek(part_offset + EXT4_MAGIC_OFFSET)
    magic_raw = f.read(2)
    if len(magic_raw) != 2 or struct.unpack("<H", magic_raw)[0] != EXT4_MAGIC:
        return None
    f.seek(part_offset + EXT4_LABEL_OFFSET)
    raw = f.read(EXT4_LABEL_LEN)
    return raw.split(b"\x00", 1)[0].decode("utf-8", errors="replace")


def _guid_from_bytes(raw: bytes) -> str:
    d1, d2, d3 = struct.unpack("<IHH", raw[:8])
    d4 = raw[8:10].hex()
    d5 = raw[10:16].hex()
    return f"{d1:08x}-{d2:04x}-{d3:04x}-{d4}-{d5}"


def find_ext4_partition(img_path: Path) -> tuple[int, int, str]:
    """ディスクイメージ（MBR/GPT または ext4 単体）から ext4 区画の (offset, size, label) を返す。"""
    file_size = img_path.stat().st_size
    ext4_parts: list[tuple[int, int, str]] = []

    with img_path.open("rb") as f:
        # まず単体の ext4 イメージか確認する
        if file_size >= EXT4_SUPER_OFFSET + 1024:
            label = _read_ext4_label(f, 0)
            if label is not None:
                return (0, file_size, label)

        f.seek(0)
        mbr = f.read(SECTOR_SIZE)
        if len(mbr) < SECTOR_SIZE or mbr[510:512] != b"\x55\xaa":
            raise RuntimeError("ディスクイメージのパーティションテーブルを読めません")

        entries = [mbr[446 + i * 16 : 446 + (i + 1) * 16] for i in range(4)]
        has_gpt = any(e[4] == 0xEE for e in entries)

        if has_gpt:
            f.seek(SECTOR_SIZE)
            hdr = f.read(92)
            if len(hdr) < 92 or hdr[:8] != b"EFI PART":
                raise RuntimeError("GPT ヘッダが不正です")
            part_lba, num_parts, part_size = struct.unpack("<QII", hdr[72:88])
            if part_size < 128 or num_parts > 256:
                raise RuntimeError("GPT パーティションテーブルの形式が不正です")
            for i in range(num_parts):
                f.seek(part_lba * SECTOR_SIZE + i * part_size)
                ent = f.read(128)
                if len(ent) < 128:
                    break
                type_guid = _guid_from_bytes(ent[:16])
                if type_guid == "00000000-0000-0000-0000-000000000000":
                    continue
                first_lba, last_lba = struct.unpack("<QQ", ent[32:48])
                if last_lba < first_lba:
                    continue
                offset = first_lba * SECTOR_SIZE
                length = (last_lba - first_lba + 1) * SECTOR_SIZE
                if offset + length > file_size:
                    continue
                label = _read_ext4_label(f, offset)
                if label is not None or type_guid == GPT_LINUX_FS_GUID:
                    if label is not None:
                        ext4_parts.append((offset, length, label))
        else:
            for ent in entries:
                part_type = ent[4]
                if part_type == 0:
                    continue
                start_lba, sectors = struct.unpack("<II", ent[8:16])
                if sectors == 0:
                    continue
                offset = start_lba * SECTOR_SIZE
                length = sectors * SECTOR_SIZE
                if offset + length > file_size:
                    continue
                label = _read_ext4_label(f, offset)
                if label is not None:
                    ext4_parts.append((offset, length, label))

    if not ext4_parts:
        raise RuntimeError("イメージ内に ext4 区画が見つかりませんでした")

    for part in ext4_parts:
        if part[2] == "NIXOS_SD":
            return part
    if len(ext4_parts) == 1:
        return ext4_parts[0]
    labels = ", ".join(p[2] or "(no label)" for p in ext4_parts)
    raise RuntimeError(f"ext4 区画が複数あり特定できません: {labels}")


def _write_secret_file(path: Path, data: bytes) -> None:
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(data)
    except Exception:
        try:
            path.unlink()
        except OSError:
            pass
        raise


def _debugfs_stat(debugfs_bin: str, part_path: Path, remote_path: str) -> dict[str, int] | None:
    proc = subprocess.run(
        [debugfs_bin, "-R", f"stat {remote_path}", str(part_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    out = proc.stdout
    if "Inode:" not in out or "Mode:" not in out:
        return None
    m_mode = re.search(r"Mode:\s*0([0-7]+)", out)
    m_uid = re.search(r"User:\s*(\d+)", out)
    m_gid = re.search(r"Group:\s*(\d+)", out)
    if not m_mode or not m_uid or not m_gid:
        return None
    return {
        "mode": int(m_mode.group(1), 8),
        "uid": int(m_uid.group(1)),
        "gid": int(m_gid.group(1)),
    }


def _ensure_dirs(
    debugfs_bin: str,
    part_path: Path,
    dirs: list[tuple[str, int, int, int]],
    tmp_dir: Path,
) -> None:
    """存在しないディレクトリだけを作成する。dirs は (path, mode, uid, gid)。"""
    cmds: list[str] = []
    for dpath, mode, uid, gid in dirs:
        if _debugfs_stat(debugfs_bin, part_path, dpath) is None:
            cmds.append(f'mkdir "{dpath}"')
            cmds.append(f'set_inode_field "{dpath}" mode 0{0o040000 | mode:o}')
            cmds.append(f'set_inode_field "{dpath}" uid {uid}')
            cmds.append(f'set_inode_field "{dpath}" gid {gid}')
    if not cmds:
        return
    cmd_file = tmp_dir / "mkdir.cmd"
    _write_secret_file(cmd_file, ("\n".join(cmds) + "\n").encode("utf-8"))
    proc = subprocess.run(
        [debugfs_bin, "-w", "-f", str(cmd_file), str(part_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"ディレクトリの作成に失敗しました: {proc.stderr.strip()}")


def _copy_range(src_path: Path, dst_path: Path, offset: int, length: int) -> None:
    chunk_size = 4 * 1024 * 1024
    remaining = length
    fd = os.open(dst_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with src_path.open("rb") as src, os.fdopen(fd, "wb") as dst:
        src.seek(offset)
        while remaining > 0:
            chunk = src.read(min(chunk_size, remaining))
            if not chunk:
                raise RuntimeError("イメージの切り出し中にファイル末尾に達しました")
            dst.write(chunk)
            remaining -= len(chunk)


def _write_back_range(src_path: Path, dst_path: Path, offset: int, length: int) -> None:
    if src_path.stat().st_size != length:
        raise RuntimeError("編集後の ext4 区画のサイズが元と一致しません")
    chunk_size = 4 * 1024 * 1024
    with src_path.open("rb") as src, dst_path.open("r+b") as dst:
        dst.seek(offset)
        while True:
            chunk = src.read(chunk_size)
            if not chunk:
                break
            dst.write(chunk)
        dst.flush()
        os.fsync(dst.fileno())


def inject_config(
    img_path: Path,
    hostname: str,
    ssid: str,
    password: str,
    hidden: bool,
    debugfs_bin: str = "debugfs",
    e2fsck_bin: str = "e2fsck",
    tmp_parent: Path | None = None,
) -> dict[str, Any]:
    """イメージの ext4 区画にホスト名と（指定時）Wi-Fi 設定を書き込み、検証する。"""
    clean_hostname = validate_hostname(hostname or "vertfx")
    nm_file: tuple[str, bytes] | None = None
    if ssid:
        nm_file = build_nmconnection(ssid, password, hidden=hidden)

    offset, length, label = find_ext4_partition(img_path)
    parent_arg = str(tmp_parent) if tmp_parent is not None else None
    tmp_root = Path(tempfile.mkdtemp(prefix="vertfx-sd-inject-", dir=parent_arg))
    os.chmod(tmp_root, 0o700)

    # SIGTERM / SIGHUP / SIGINT でも finally の削除を確実に走らせる
    prev_handlers: dict[int, Any] = {}

    def _handle_signal(signum: int, _frame: Any) -> None:
        raise SystemExit(128 + signum)

    for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
        try:
            prev_handlers[sig] = signal.getsignal(sig)
            signal.signal(sig, _handle_signal)
        except (ValueError, OSError):
            pass

    try:
        part_path = tmp_root / "rootfs.ext4"
        if offset == 0 and length == img_path.stat().st_size:
            shutil.copy2(img_path, part_path)
            os.chmod(part_path, 0o600)
        else:
            _copy_range(img_path, part_path, offset, length)

        # /var/lib/vertfx が既にあればその所有者（vertfx:vertfx）を引き継ぐ
        var_lib_stat = _debugfs_stat(debugfs_bin, part_path, "/var/lib/vertfx")
        state_uid = var_lib_stat["uid"] if var_lib_stat else 0
        state_gid = var_lib_stat["gid"] if var_lib_stat else 0

        required_dirs = [
            ("/var", 0o755, 0, 0),
            ("/var/lib", 0o755, 0, 0),
            ("/var/lib/vertfx", 0o755, state_uid, state_gid),
            ("/var/lib/vertfx/hostname-state", 0o755, state_uid, state_gid),
        ]
        if nm_file is not None:
            required_dirs.extend(
                [
                    ("/etc", 0o755, 0, 0),
                    ("/etc/NetworkManager", 0o755, 0, 0),
                    ("/etc/NetworkManager/system-connections", 0o700, 0, 0),
                ]
            )
        _ensure_dirs(debugfs_bin, part_path, required_dirs, tmp_root)

        writes: list[tuple[str, bytes, int, int, int, str]] = []
        hostname_bytes = f"{clean_hostname}\n".encode("utf-8")
        hostname_remote = "/var/lib/vertfx/hostname-state/hostname"
        writes.append(
            (hostname_remote, hostname_bytes, 0o644, state_uid, state_gid, "hostname")
        )
        if nm_file is not None:
            fname, nm_bytes = nm_file
            nm_remote = f"/etc/NetworkManager/system-connections/{fname}"
            writes.append((nm_remote, nm_bytes, 0o600, 0, 0, "nmconnection"))

        cmd_lines: list[str] = []
        for idx, (remote, data, mode, uid, gid, tag) in enumerate(writes):
            local_file = tmp_root / f"payload-{idx}-{tag}"
            _write_secret_file(local_file, data)
            if _debugfs_stat(debugfs_bin, part_path, remote) is not None:
                cmd_lines.append(f'rm "{remote}"')
            cmd_lines.append(f'write "{local_file}" "{remote}"')
            cmd_lines.append(f'set_inode_field "{remote}" mode 0{0o100000 | mode:o}')
            cmd_lines.append(f'set_inode_field "{remote}" uid {uid}')
            cmd_lines.append(f'set_inode_field "{remote}" gid {gid}')

        write_cmd_file = tmp_root / "write.cmd"
        _write_secret_file(write_cmd_file, ("\n".join(cmd_lines) + "\n").encode("utf-8"))
        proc = subprocess.run(
            [debugfs_bin, "-w", "-f", str(write_cmd_file), str(part_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        if proc.returncode != 0:
            raise RuntimeError("ext4 区画への設定書き込みに失敗しました")

        # 書き込んだファイルを dump してバイト一致・権限・所有者を検証する
        verify_lines: list[str] = []
        verify_paths: list[Path] = []
        for idx, (remote, _, _, _, _, tag) in enumerate(writes):
            dump_file = tmp_root / f"verify-{idx}-{tag}"
            verify_paths.append(dump_file)
            verify_lines.append(f'dump "{remote}" "{dump_file}"')

        verify_cmd_file = tmp_root / "verify.cmd"
        _write_secret_file(verify_cmd_file, ("\n".join(verify_lines) + "\n").encode("utf-8"))
        vproc = subprocess.run(
            [debugfs_bin, "-f", str(verify_cmd_file), str(part_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        if vproc.returncode != 0:
            raise RuntimeError("書き込み後の読み返し検証に失敗しました")

        for (remote, expected, want_mode, want_uid, want_gid, _), dump_file in zip(
            writes, verify_paths
        ):
            if not dump_file.exists():
                raise RuntimeError(f"書き込んだファイルを確認できませんでした: {remote}")
            actual = dump_file.read_bytes()
            if actual != expected:
                raise RuntimeError(f"書き込んだ内容が一致しません: {remote}")
            st = _debugfs_stat(debugfs_bin, part_path, remote)
            if st is None:
                raise RuntimeError(f"inode 情報を取得できませんでした: {remote}")
            if (st["mode"] & 0o7777) != want_mode:
                raise RuntimeError(
                    f"権限が期待値と異なります: {remote} (got {st['mode'] & 0o7777:o}, want {want_mode:o})"
                )
            if st["uid"] != want_uid or st["gid"] != want_gid:
                raise RuntimeError(
                    f"所有者が期待値と異なります: {remote} (got {st['uid']}:{st['gid']}, want {want_uid}:{want_gid})"
                )

        # fsck でファイルシステムの整合性を確認する
        fsck = subprocess.run(
            [e2fsck_bin, "-fn", str(part_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        if fsck.returncode != 0:
            raise RuntimeError(
                f"e2fsck -fn が失敗しました（終了コード {fsck.returncode}）: {fsck.stdout.strip()} {fsck.stderr.strip()}"
            )

        _write_back_range(part_path, img_path, offset, length)
        return {
            "label": label,
            "hostname": clean_hostname,
            "hostname_path": hostname_remote,
            "wifi_file": f"/etc/NetworkManager/system-connections/{nm_file[0]}"
            if nm_file
            else None,
        }
    finally:
        shutil.rmtree(tmp_root, ignore_errors=True)
        for sig, handler in prev_handlers.items():
            try:
                signal.signal(sig, handler)
            except (ValueError, OSError):
                pass


def _cmd_validate_ssid(_args: argparse.Namespace) -> int:
    raw = sys.stdin.read().rstrip("\r\n")
    validate_ssid(raw)
    return 0


def _cmd_validate_password(_args: argparse.Namespace) -> int:
    raw = sys.stdin.read().rstrip("\r\n")
    validate_password(raw)
    return 0


def _cmd_validate_hostname(_args: argparse.Namespace) -> int:
    raw = sys.stdin.read().rstrip("\r\n")
    validate_hostname(raw)
    return 0


def _cmd_list_disks(_args: argparse.Namespace) -> int:
    raw_list = subprocess.check_output(
        ["diskutil", "list", "-plist", "external", "physical"]
    )
    listed = plistlib.loads(raw_list)
    info_map: dict[str, bytes] = {}
    for dev_id in listed.get("WholeDisks") or []:
        if isinstance(dev_id, str) and re.fullmatch(r"disk\d+", dev_id):
            info_map[dev_id] = subprocess.check_output(
                ["diskutil", "info", "-plist", dev_id]
            )
    disks = filter_external_physical_disks(raw_list, info_map)
    for d in disks:
        proto = f" [{d['protocol']}]" if d["protocol"] else ""
        print(f"{d['id']}\t{d['size']}\t{format_size(d['size'])}\t{d['name']}{proto}\t{d['name']}")
    return 0


def _cmd_verify_disk(args: argparse.Namespace) -> int:
    raw_info = subprocess.check_output(["diskutil", "info", "-plist", args.disk])
    verify_disk_matches(raw_info, args.disk, args.name, args.size)
    return 0


def _cmd_inject(args: argparse.Namespace) -> int:
    # パスワードや SSID をコマンド引数に出さないよう、標準入力（NUL 区切り）で受け取る
    raw = sys.stdin.buffer.read()
    parts = raw.decode("utf-8").split("\0")
    if len(parts) != 4:
        raise ValueError("標準入力の形式が不正です（hostname\\0ssid\\0password\\0hidden）")
    hostname, ssid, password, hidden_flag = parts
    result = inject_config(
        Path(args.image),
        hostname=hostname,
        ssid=ssid,
        password=password,
        hidden=(hidden_flag == "1"),
        debugfs_bin=args.debugfs,
        e2fsck_bin=args.e2fsck,
        tmp_parent=Path(args.tmp_dir) if args.tmp_dir else None,
    )
    print(f"ext4 ラベル: {result['label'] or '(なし)'}")
    print(f"ホスト名: {result['hostname']} -> {result['hostname_path']}")
    if result["wifi_file"]:
        print(f"Wi-Fi 設定: {result['wifi_file']} (root:root 0600)")
    else:
        print("Wi-Fi 設定: なし")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="vertfx SD イメージ設定ツール")
    sub = parser.add_subparsers(dest="cmd", required=True)

    sub.add_parser("validate-ssid")
    sub.add_parser("validate-password")
    sub.add_parser("validate-hostname")
    sub.add_parser("list-disks")

    p_verify = sub.add_parser("verify-disk")
    p_verify.add_argument("disk")
    p_verify.add_argument("name")
    p_verify.add_argument("size", type=int)

    p_inject = sub.add_parser("inject")
    p_inject.add_argument("--image", required=True)
    p_inject.add_argument("--debugfs", default="debugfs")
    p_inject.add_argument("--e2fsck", default="e2fsck")
    p_inject.add_argument("--tmp-dir")

    args = parser.parse_args(argv)
    try:
        if args.cmd == "validate-ssid":
            return _cmd_validate_ssid(args)
        if args.cmd == "validate-password":
            return _cmd_validate_password(args)
        if args.cmd == "validate-hostname":
            return _cmd_validate_hostname(args)
        if args.cmd == "list-disks":
            return _cmd_list_disks(args)
        if args.cmd == "verify-disk":
            return _cmd_verify_disk(args)
        if args.cmd == "inject":
            return _cmd_inject(args)
    except Exception as exc:
        print(f"エラー: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
