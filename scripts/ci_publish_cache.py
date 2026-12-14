#!/usr/bin/env python3
"""Raspberry Pi 5 用の NixOS toplevel 差分とチャンネル情報を GitHub Release (cache) へ公開する。"""

from __future__ import annotations

import concurrent.futures
import json
import os
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

PUBLIC_CACHES = (
    "https://cache.nixos.org",
    "https://nixos-raspberrypi.cachix.org",
)
RELEASE_TAG = "cache"
NIX_CACHE_INFO = "StoreDir: /nix/store\nWantMassQuery: 1\nPriority: 50\n"


def run(cmd: list[str], *, input_text: str | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, input=input_text, text=True, capture_output=True, check=check)


def store_hash(path: str) -> str:
    return Path(path).name.split("-", 1)[0]


def exists_in_public_cache(path_hash: str) -> bool:
    for base in PUBLIC_CACHES:
        url = f"{base}/{path_hash}.narinfo"
        req = urllib.request.Request(url, method="HEAD", headers={"User-Agent": "vertfx-ci"})
        try:
            with urllib.request.urlopen(req, timeout=10) as resp:
                if 200 <= resp.status < 300:
                    return True
        except urllib.error.HTTPError as e:
            if e.code == 404:
                continue
        except Exception:
            continue
    return False


def ensure_cache_release(repo: str, default_branch: str) -> int:
    res = run(["gh", "api", f"/repos/{repo}/releases/tags/{RELEASE_TAG}"], check=False)
    if res.returncode == 0:
        info = json.loads(res.stdout)
        if not info.get("prerelease"):
            # リポジトリの「最新リリース」として表に出ないよう pre-release にしておく
            run(
                [
                    "gh",
                    "api",
                    "--method",
                    "PATCH",
                    f"/repos/{repo}/releases/{info['id']}",
                    "-F",
                    "prerelease=true",
                ]
            )
        return int(info["id"])

    create = run(
        [
            "gh",
            "release",
            "create",
            RELEASE_TAG,
            "--target",
            default_branch,
            "--prerelease",
            "--title",
            "Nix Binary Cache",
            "--notes",
            "Raspberry Pi 5 用 Nix バイナリキャッシュとチャンネル情報（自動生成）",
        ],
        check=False,
    )
    if create.returncode != 0:
        # 他のブランチの CI と同時に作成が走った場合は再取得で救う
        retry = run(["gh", "api", f"/repos/{repo}/releases/tags/{RELEASE_TAG}"], check=False)
        if retry.returncode != 0:
            raise RuntimeError(f"Release {RELEASE_TAG} の作成に失敗した: {create.stderr}")
        return int(json.loads(retry.stdout)["id"])

    info = run(["gh", "api", f"/repos/{repo}/releases/tags/{RELEASE_TAG}"])
    return int(json.loads(info.stdout)["id"])


def list_existing_assets(repo: str, release_id: int) -> set[str]:
    res = run(
        [
            "gh",
            "api",
            "--paginate",
            "--slurp",
            f"/repos/{repo}/releases/{release_id}/assets?per_page=100",
        ]
    )
    pages = json.loads(res.stdout)
    names: set[str] = set()
    for page in pages:
        for asset in page:
            names.add(asset["name"])
    return names


def upload_asset(file_path: Path) -> None:
    res = run(["gh", "release", "upload", RELEASE_TAG, str(file_path)], check=False)
    if res.returncode == 0:
        return
    # 別ブランチと同一の .narinfo / .nar.zst が同時に上がった場合は重複として無視する
    if "already_exists" in res.stderr or "422" in res.stderr:
        print(f"既に存在するため飛ばす: {file_path.name}")
        return
    raise RuntimeError(f"{file_path.name} のアップロードに失敗した: {res.stderr}")


def main() -> int:
    signing_key = os.environ.get("NIX_CACHE_SIGNING_KEY", "").strip()
    if not signing_key:
        print(
            "エラー: NIX_CACHE_SIGNING_KEY Secret が未設定のためキャッシュを公開できない",
            file=sys.stderr,
        )
        return 1

    repo = os.environ["GITHUB_REPOSITORY"]
    default_branch = os.environ.get("DEFAULT_BRANCH", "master")
    toplevel = str(Path(os.environ["TOPLEVEL"]).resolve())
    commit = os.environ["COMMIT"]
    event_name = os.environ["EVENT_NAME"]
    pr_number_raw = os.environ.get("PR_NUMBER", "").strip()
    pr_title = os.environ.get("PR_TITLE", "")

    if event_name == "pull_request":
        pr_number = int(pr_number_raw)
        channel = f"pr-{pr_number}"
        channel_filename = f"channel-pr-{pr_number}-{commit}.json"
    else:
        pr_number = None
        pr_title = None
        channel = "master"
        channel_filename = f"channel-master-{commit}.json"

    release_id = ensure_cache_release(repo, default_branch)
    existing_assets = list_existing_assets(repo, release_id)
    print(f"既存の Release 資産数: {len(existing_assets)}")
    if len(existing_assets) >= 900:
        print(
            f"警告: Release 資産数が上限 1000 に近い（現在 {len(existing_assets)} 件）",
            file=sys.stderr,
        )

    closure = run(["nix", "path-info", "-r", toplevel]).stdout.splitlines()
    closure = [p for p in closure if p.strip()]
    print(f"toplevel の全パス数: {len(closure)}")

    # 公開キャッシュ（cache.nixos.org / nixos-raspberrypi.cachix.org）に無いものだけを抽出する
    missing_from_public: list[str] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=16) as pool:
        futures = {pool.submit(exists_in_public_cache, store_hash(p)): p for p in closure}
        for fut in concurrent.futures.as_completed(futures):
            p = futures[fut]
            if not fut.result():
                missing_from_public.append(p)

    to_upload_paths = [
        p for p in missing_from_public if f"{store_hash(p)}.narinfo" not in existing_assets
    ]
    skipped_existing = [
        p for p in missing_from_public if f"{store_hash(p)}.narinfo" in existing_assets
    ]
    print(
        f"公開キャッシュ外: {len(missing_from_public)} 件（既存スキップ: {len(skipped_existing)} 件、新規アップロード対象: {len(to_upload_paths)} 件）"
    )

    with tempfile.TemporaryDirectory() as tmp_dir_str:
        tmp_dir = Path(tmp_dir_str)
        os.chmod(tmp_dir, 0o700)
        key_file = tmp_dir / "signing-key"
        key_file.write_text(signing_key + "\n", encoding="utf-8")
        os.chmod(key_file, 0o600)

        stage_dir = tmp_dir / "stage"
        upload_dir = tmp_dir / "upload"
        stage_dir.mkdir()
        upload_dir.mkdir()

        if to_upload_paths:
            # 署名してから file:// キャッシュへ書き出す
            sign_res = run(
                ["nix", "store", "sign", "--key-file", str(key_file), "--stdin"],
                input_text="\n".join(to_upload_paths) + "\n",
                check=False,
            )
            if sign_res.returncode != 0:
                print(f"エラー: nix store sign に失敗した:\n{sign_res.stderr}", file=sys.stderr)
                return 1

            # 既に公開キャッシュか Release に存在するパスはダミーの narinfo を置いて nix copy をスキップさせる
            upload_hashes = {store_hash(p) for p in to_upload_paths}
            dummy_hashes: set[str] = set()
            for p in closure:
                h = store_hash(p)
                if h not in upload_hashes:
                    dummy_hashes.add(h)
                    (stage_dir / f"{h}.narinfo").write_text(
                        f"StorePath: {p}\n"
                        f"URL: nar/dummy.nar.zst\n"
                        f"Compression: zstd\n"
                        f"NarHash: sha256:0000000000000000000000000000000000000000000000000000\n"
                        f"NarSize: 1\n",
                        encoding="utf-8",
                    )

            copy_res = run(
                [
                    "nix",
                    "copy",
                    "--no-check-sigs",
                    "--to",
                    f"file://{stage_dir}?compression=zstd",
                    *to_upload_paths,
                ],
                check=False,
            )
            if copy_res.returncode != 0:
                print(f"エラー: nix copy に失敗した:\n{copy_res.stderr}", file=sys.stderr)
                return 1

            for h in dummy_hashes:
                (stage_dir / f"{h}.narinfo").unlink(missing_ok=True)

            # Release 資産は平らな名前しか置けないため narinfo の URL: から nar/ を外す
            for narinfo_path in stage_dir.glob("*.narinfo"):
                text = narinfo_path.read_text(encoding="utf-8")
                rewritten = re.sub(r"^URL:\s*nar/", "URL: ", text, flags=re.MULTILINE)
                (upload_dir / narinfo_path.name).write_text(rewritten, encoding="utf-8")

            nar_dir = stage_dir / "nar"
            if nar_dir.exists():
                for nar_file in nar_dir.iterdir():
                    if nar_file.is_file() and nar_file.name not in existing_assets:
                        nar_file.rename(upload_dir / nar_file.name)

        if "nix-cache-info" not in existing_assets:
            (upload_dir / "nix-cache-info").write_text(NIX_CACHE_INFO, encoding="utf-8")

        if channel_filename not in existing_assets:
            channel_body = {
                "channel": channel,
                "pr_number": pr_number,
                "pr_title": pr_title if pr_number is not None else None,
                "commit": commit,
                "toplevel": toplevel,
                "created_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            }
            (upload_dir / channel_filename).write_text(
                json.dumps(channel_body, ensure_ascii=False, indent=2) + "\n",
                encoding="utf-8",
            )

        files = sorted(p for p in upload_dir.iterdir() if p.is_file() and p.name not in existing_assets)
        print(f"アップロードするファイル数: {len(files)}")
        for f in files:
            print(f"  アップロード: {f.name}")
            upload_asset(f)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
