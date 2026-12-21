#!/usr/bin/env python3
"""Raspberry Pi 5 用の NixOS toplevel 差分とチャンネル情報を GitHub Release (cache) へ公開する。"""

from __future__ import annotations

import concurrent.futures
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from collections.abc import Callable
from datetime import datetime, timezone
from pathlib import Path

try:
    import ci_cleanup_cache
except ModuleNotFoundError:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import ci_cleanup_cache

PUBLIC_CACHES = (
    "https://cache.nixos.org",
    "https://nixos-raspberrypi.cachix.org",
)
RELEASE_TAG = "cache"
NIX_CACHE_INFO = "StoreDir: /nix/store\nWantMassQuery: 1\nPriority: 50\n"
MAX_RELEASE_ASSETS = 1000
CLEANUP_THRESHOLD = 900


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


def is_duplicate_asset_error(stderr: str, filename: str) -> bool:
    """gh release upload の stderr が対象ファイルの同名重複エラーかどうかを判定する。"""
    if f"asset under the same name already exists: [{filename}]" in stderr:
        return True
    return (
        "HTTP 422" in stderr
        and "ReleaseAsset.name already exists" in stderr
        and filename in stderr
    )


def upload_asset(file_path: Path) -> None:
    res = run(["gh", "release", "upload", RELEASE_TAG, str(file_path)], check=False)
    if res.returncode == 0:
        return
    # 別ブランチと同一の .narinfo / .nar.zst が同時に上がった場合は同名重複として無視する。
    # GitHub API は上限 1000 件超過時も HTTP 422 を返すため、422 全体ではスキップしない。
    if is_duplicate_asset_error(res.stderr, file_path.name):
        print(f"既に存在するため飛ばす: {file_path.name}")
        return
    raise RuntimeError(f"{file_path.name} のアップロードに失敗した: {res.stderr}")


def get_closure(toplevel: str) -> list[str]:
    closure = run(["nix", "path-info", "-r", toplevel]).stdout.splitlines()
    return [p for p in closure if p.strip()]


def find_missing_from_public(closure: list[str]) -> list[str]:
    missing_from_public: list[str] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=16) as pool:
        futures = {pool.submit(exists_in_public_cache, store_hash(p)): p for p in closure}
        for fut in concurrent.futures.as_completed(futures):
            p = futures[fut]
            if not fut.result():
                missing_from_public.append(p)
    return missing_from_public


def compute_upload_paths(
    missing_from_public: list[str],
    existing_assets: set[str],
) -> tuple[list[str], list[str]]:
    to_upload_paths = [
        p for p in missing_from_public if f"{store_hash(p)}.narinfo" not in existing_assets
    ]
    skipped_existing = [
        p for p in missing_from_public if f"{store_hash(p)}.narinfo" in existing_assets
    ]
    return to_upload_paths, skipped_existing


def estimate_new_asset_count(
    to_upload_paths: list[str],
    existing_assets: set[str],
    channel_filename: str,
) -> int:
    # 1 パスあたり .narinfo と .nar.zst の最大 2 ファイルが新規追加される
    count = len(to_upload_paths) * 2
    if "nix-cache-info" not in existing_assets:
        count += 1
    if channel_filename not in existing_assets:
        count += 1
    return count


def _upload_sort_key(path: Path, channel_filename: str) -> tuple[int, str]:
    name = path.name
    if name == channel_filename:
        return (3, name)
    if name == "nix-cache-info":
        return (2, name)
    if name.endswith(".narinfo"):
        return (1, name)
    return (0, name)


def collect_upload_files(
    upload_dir: Path,
    existing_assets: set[str],
    channel_filename: str,
) -> list[Path]:
    """アップロード対象ファイルを並べる（.nar.zst -> .narinfo -> nix-cache-info -> channel の順）。"""
    return sorted(
        (p for p in upload_dir.iterdir() if p.is_file() and p.name not in existing_assets),
        key=lambda p: _upload_sort_key(p, channel_filename),
    )


def stage_upload_files(
    *,
    work_dir: Path,
    key_file: Path,
    closure: list[str],
    to_upload_paths: list[str],
    existing_assets: set[str],
    channel_filename: str,
    channel_body: dict[str, object],
) -> list[Path]:
    stage_dir = work_dir / "stage"
    upload_dir = work_dir / "upload"
    shutil.rmtree(stage_dir, ignore_errors=True)
    shutil.rmtree(upload_dir, ignore_errors=True)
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
            raise RuntimeError(f"nix store sign に失敗した:\n{sign_res.stderr}")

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
            raise RuntimeError(f"nix copy に失敗した:\n{copy_res.stderr}")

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
        (upload_dir / channel_filename).write_text(
            json.dumps(channel_body, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )

    return collect_upload_files(upload_dir, existing_assets, channel_filename)


def publish_cache(
    *,
    repo: str,
    default_branch: str,
    toplevel: str,
    commit: str,
    event_name: str,
    pr_number_raw: str,
    pr_title: str,
    signing_key: str,
    cleanup_fn: Callable[[str], object] = ci_cleanup_cache.cleanup_cache,
    stage_fn: Callable[..., list[Path]] = stage_upload_files,
    upload_fn: Callable[[Path], None] = upload_asset,
    list_assets_fn: Callable[[str, int], set[str]] = list_existing_assets,
    ensure_release_fn: Callable[[str, str], int] = ensure_cache_release,
    closure_fn: Callable[[str], list[str]] = get_closure,
    missing_public_fn: Callable[[list[str]], list[str]] = find_missing_from_public,
) -> int:
    if not signing_key.strip():
        print(
            "エラー: NIX_CACHE_SIGNING_KEY Secret が未設定のためキャッシュを公開できない",
            file=sys.stderr,
        )
        return 1

    if event_name == "pull_request":
        pr_number: int | None = int(pr_number_raw)
        channel = f"pr-{pr_number}"
        channel_filename = f"channel-pr-{pr_number}-{commit}.json"
    else:
        pr_number = None
        pr_title = ""
        channel = "master"
        channel_filename = f"channel-master-{commit}.json"

    release_id = ensure_release_fn(repo, default_branch)
    existing_assets = list_assets_fn(repo, release_id)
    print(f"既存の Release 資産数: {len(existing_assets)}")

    closure = closure_fn(toplevel)
    print(f"toplevel の全パス数: {len(closure)}")

    # 公開キャッシュ（cache.nixos.org / nixos-raspberrypi.cachix.org）に無いものだけを抽出する
    missing_from_public = missing_public_fn(closure)
    to_upload_paths, skipped_existing = compute_upload_paths(missing_from_public, existing_assets)
    print(
        f"公開キャッシュ外: {len(missing_from_public)} 件（既存スキップ: {len(skipped_existing)} 件、新規アップロード対象: {len(to_upload_paths)} 件）"
    )

    channel_body: dict[str, object] = {
        "channel": channel,
        "pr_number": pr_number,
        "pr_title": pr_title if pr_number is not None else None,
        "commit": commit,
        "toplevel": toplevel,
        "created_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }

    with tempfile.TemporaryDirectory() as tmp_dir_str:
        tmp_dir = Path(tmp_dir_str)
        os.chmod(tmp_dir, 0o700)
        key_file = tmp_dir / "signing-key"
        key_file.write_text(signing_key.strip() + "\n", encoding="utf-8")
        os.chmod(key_file, 0o600)

        def run_cleanup_and_recompute(reason: str) -> tuple[set[str], list[str]]:
            print(reason)
            cleanup_fn(repo)
            refreshed = list_assets_fn(repo, release_id)
            paths, skipped = compute_upload_paths(missing_from_public, refreshed)
            print(
                f"片付け後の既存 Release 資産数: {len(refreshed)} 件"
                f"（既存スキップ: {len(skipped)} 件、新規アップロード対象: {len(paths)} 件）"
            )
            return refreshed, paths

        cleaned = False
        estimated_new = estimate_new_asset_count(to_upload_paths, existing_assets, channel_filename)
        if len(existing_assets) + estimated_new > CLEANUP_THRESHOLD:
            existing_assets, to_upload_paths = run_cleanup_and_recompute(
                f"Release 資産数が上限に近づくため事前に片付けを実行する"
                f"（既存: {len(existing_assets)} 件、新規見込み: {estimated_new} 件、閾値: {CLEANUP_THRESHOLD} 件）"
            )
            cleaned = True

        files = stage_fn(
            work_dir=tmp_dir,
            key_file=key_file,
            closure=closure,
            to_upload_paths=to_upload_paths,
            existing_assets=existing_assets,
            channel_filename=channel_filename,
            channel_body=channel_body,
        )

        # 概算より実ファイル数が多かった場合でも閾値超過を逃さず片付ける
        if not cleaned and len(existing_assets) + len(files) > CLEANUP_THRESHOLD:
            existing_assets, to_upload_paths = run_cleanup_and_recompute(
                f"アップロード予定数が閾値を超えるため片付けを実行する"
                f"（既存: {len(existing_assets)} 件、新規: {len(files)} 件、閾値: {CLEANUP_THRESHOLD} 件）"
            )
            cleaned = True
            files = stage_fn(
                work_dir=tmp_dir,
                key_file=key_file,
                closure=closure,
                to_upload_paths=to_upload_paths,
                existing_assets=existing_assets,
                channel_filename=channel_filename,
                channel_body=channel_body,
            )

        projected_total = len(existing_assets) + len(files)
        if projected_total > MAX_RELEASE_ASSETS:
            raise RuntimeError(
                f"片付け後も Release 資産数が上限 {MAX_RELEASE_ASSETS} を超えるためアップロードを中止する"
                f"（既存: {len(existing_assets)} 件、新規: {len(files)} 件、合計: {projected_total} 件）"
            )
        if projected_total > CLEANUP_THRESHOLD:
            print(
                f"警告: 片付け後の予定 Release 資産数が上限 {MAX_RELEASE_ASSETS} に近い"
                f"（既存: {len(existing_assets)} 件、新規: {len(files)} 件、合計: {projected_total} 件）",
                file=sys.stderr,
            )

        print(f"アップロードするファイル数: {len(files)}")
        for f in files:
            print(f"  アップロード: {f.name}")
            upload_fn(f)

    return 0


def main() -> int:
    signing_key = os.environ.get("NIX_CACHE_SIGNING_KEY", "").strip()
    repo = os.environ["GITHUB_REPOSITORY"]
    default_branch = os.environ.get("DEFAULT_BRANCH", "master")
    toplevel = str(Path(os.environ["TOPLEVEL"]).resolve())
    commit = os.environ["COMMIT"]
    event_name = os.environ["EVENT_NAME"]
    pr_number_raw = os.environ.get("PR_NUMBER", "").strip()
    pr_title = os.environ.get("PR_TITLE", "")

    return publish_cache(
        repo=repo,
        default_branch=default_branch,
        toplevel=toplevel,
        commit=commit,
        event_name=event_name,
        pr_number_raw=pr_number_raw,
        pr_title=pr_title,
        signing_key=signing_key,
    )


if __name__ == "__main__":
    raise SystemExit(main())
