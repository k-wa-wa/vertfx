#!/usr/bin/env python3
"""Release (cache) の古い PR ビルドのチャンネル資産と、どこからも参照されないキャッシュ資産を削除する。"""

from __future__ import annotations

import concurrent.futures
import json
import os
import re
import subprocess
import sys
import urllib.request
from collections import deque
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone

RELEASE_TAG = "cache"
KEEP_MASTER_CHANNELS = 3
MASTER_CHANNEL_GRACE = timedelta(days=1)
# アップロードは .nar.zst・.narinfo が先、チャンネル情報が最後なので、途中のファイルは未参照に見える。
# 別のブランチが置いている途中のファイルを消さないための猶予である（アップロードは数分で終わる）。
UNREFERENCED_GRACE = timedelta(hours=1)
MAX_ASSETS_WARN = 800
CHANNEL_MASTER_RE = re.compile(r"^channel-master-([0-9a-fA-F]{7,64})\.json$")
CHANNEL_PR_RE = re.compile(r"^channel-pr-(\d+)-([0-9a-fA-F]{7,64})\.json$")


@dataclass(frozen=True)
class CleanupResult:
    """片付け実行後の資産数の集計結果。"""

    before_count: int
    deleted_count: int
    remaining_count: int
    kept_channels_count: int
    reachable_count: int


def gh_api_json(path: str) -> object:
    res = subprocess.run(["gh", "api", path], text=True, capture_output=True, check=True)
    return json.loads(res.stdout)


def gh_api_paginated(path: str) -> list[dict]:
    res = subprocess.run(
        ["gh", "api", "--paginate", "--slurp", path],
        text=True,
        capture_output=True,
        check=True,
    )
    pages = json.loads(res.stdout)
    items: list[dict] = []
    for page in pages:
        items.extend(page)
    return items


def delete_asset(repo: str, asset_id: int, name: str) -> None:
    subprocess.run(
        ["gh", "api", "--method", "DELETE", f"/repos/{repo}/releases/assets/{asset_id}"],
        text=True,
        capture_output=True,
        check=True,
    )
    print(f"  削除: {name}")


def parse_iso(ts: str) -> datetime:
    return datetime.fromisoformat(ts.replace("Z", "+00:00"))


def asset_time(asset: dict) -> datetime:
    return parse_iso(asset.get("updated_at") or asset["created_at"])


def download_text(url: str) -> str:
    req = urllib.request.Request(url, headers={"User-Agent": "vertfx-ci-cleanup"})
    with urllib.request.urlopen(req, timeout=20) as resp:
        return resp.read().decode("utf-8")


def parse_narinfo(text: str) -> tuple[str | None, list[str]]:
    nar_file: str | None = None
    refs: list[str] = []
    for line in text.splitlines():
        if line.startswith("URL:"):
            val = line.split(":", 1)[1].strip()
            nar_file = val.removeprefix("nar/")
        elif line.startswith("References:"):
            val = line.split(":", 1)[1].strip()
            for item in val.split():
                refs.append(item.split("-", 1)[0])
    return nar_file, refs


def cleanup_cache(repo: str, *, now: datetime | None = None) -> CleanupResult:
    """古い PR ビルドのチャンネル資産と、どこからも参照されないキャッシュ資産を削除する。"""
    now = now or datetime.now(timezone.utc)
    master_cutoff = now - MASTER_CHANNEL_GRACE
    unreferenced_cutoff = now - UNREFERENCED_GRACE

    rel_check = subprocess.run(
        ["gh", "api", f"/repos/{repo}/releases/tags/{RELEASE_TAG}"],
        text=True,
        capture_output=True,
        check=False,
    )
    if rel_check.returncode != 0:
        print(f"Release {RELEASE_TAG} がまだ存在しないため何もしない")
        return CleanupResult(
            before_count=0,
            deleted_count=0,
            remaining_count=0,
            kept_channels_count=0,
            reachable_count=0,
        )
    release_id = int(json.loads(rel_check.stdout)["id"])

    assets = gh_api_paginated(f"/repos/{repo}/releases/{release_id}/assets?per_page=100")
    open_pulls = gh_api_paginated(f"/repos/{repo}/pulls?state=open&per_page=100")
    open_pr_nums = {int(pr["number"]) for pr in open_pulls}

    print(f"Release {RELEASE_TAG} の資産数: {len(assets)}、開いている PR 数: {len(open_pr_nums)}")

    master_channels: list[dict] = []
    pr_channels_by_num: dict[int, list[dict]] = {}
    closed_pr_channel_assets: list[dict] = []
    narinfo_assets: dict[str, dict] = {}
    other_assets: list[dict] = []

    for asset in assets:
        name = asset["name"]
        if CHANNEL_MASTER_RE.match(name):
            master_channels.append(asset)
        elif m := CHANNEL_PR_RE.match(name):
            pr_num = int(m.group(1))
            if pr_num in open_pr_nums:
                pr_channels_by_num.setdefault(pr_num, []).append(asset)
            else:
                closed_pr_channel_assets.append(asset)
        elif name.endswith(".narinfo"):
            store_hash = name.removesuffix(".narinfo")
            narinfo_assets[store_hash] = asset
        else:
            other_assets.append(asset)

    # 保持するチャンネル資産を決める（master は最新 3 件 + 1 日以内、開いている PR は最新 1 件だけ）
    kept_channels: list[dict] = []
    stale_channels: list[dict] = []

    master_channels.sort(key=lambda a: (asset_time(a), int(a["id"])), reverse=True)
    for idx, asset in enumerate(master_channels):
        if idx < KEEP_MASTER_CHANNELS or asset_time(asset) >= master_cutoff:
            kept_channels.append(asset)
        else:
            stale_channels.append(asset)

    for items in pr_channels_by_num.values():
        items.sort(key=lambda a: (asset_time(a), int(a["id"])), reverse=True)
        kept_channels.append(items[0])
        stale_channels.extend(items[1:])

    # 保持するチャンネルから辿れるストアパス（narinfo / nar）を集める
    root_hashes: list[str] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        futures = {
            pool.submit(download_text, a["browser_download_url"]): a for a in kept_channels
        }
        for fut in concurrent.futures.as_completed(futures):
            body = json.loads(fut.result())
            toplevel = body["toplevel"]
            root_hashes.append(toplevel.rsplit("/", 1)[-1].split("-", 1)[0])

    # Release 上の .narinfo を読んで参照グラフを組む
    narinfo_graph: dict[str, tuple[str | None, list[str]]] = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=16) as pool:
        futures = {
            pool.submit(download_text, a["browser_download_url"]): h
            for h, a in narinfo_assets.items()
        }
        for fut in concurrent.futures.as_completed(futures):
            h = futures[fut]
            narinfo_graph[h] = parse_narinfo(fut.result())

    reachable_names: set[str] = {"nix-cache-info", *(a["name"] for a in kept_channels)}
    visited_hashes: set[str] = set()
    queue: deque[str] = deque(root_hashes)
    while queue:
        h = queue.popleft()
        if h in visited_hashes:
            continue
        visited_hashes.add(h)
        if h not in narinfo_assets:
            continue
        reachable_names.add(narinfo_assets[h]["name"])
        nar_file, refs = narinfo_graph.get(h, (None, []))
        if nar_file:
            reachable_names.add(nar_file)
        for r in refs:
            if r not in visited_hashes:
                queue.append(r)

    to_delete: list[dict] = []
    # 閉じた PR のチャンネル資産は経過時間にかかわらず即削除する
    to_delete.extend(closed_pr_channel_assets)
    # 役目を終えた古いチャンネル資産も削除する
    to_delete.extend(stale_channels)
    # どのチャンネルからも参照されないキャッシュ資産（.narinfo / .nar.zst 等）のうち猶予を過ぎたものを削除する
    for asset in [*narinfo_assets.values(), *other_assets]:
        if asset["name"] not in reachable_names and asset_time(asset) < unreferenced_cutoff:
            to_delete.append(asset)

    print(
        f"保持チャンネル: {len(kept_channels)} 件、到達可能資産: {len(reachable_names)} 件、削除対象: {len(to_delete)} 件"
    )
    for asset in to_delete:
        delete_asset(repo, int(asset["id"]), asset["name"])

    remaining = len(assets) - len(to_delete)
    print(f"片付け後の残存資産数: {remaining} / 1000")
    if remaining >= MAX_ASSETS_WARN:
        print(
            f"警告: 残存資産数（{remaining}）が GitHub Release 上限 1000 に近づいている",
            file=sys.stderr,
        )
    return CleanupResult(
        before_count=len(assets),
        deleted_count=len(to_delete),
        remaining_count=remaining,
        kept_channels_count=len(kept_channels),
        reachable_count=len(reachable_names),
    )


def main() -> int:
    repo = os.environ["GITHUB_REPOSITORY"]
    cleanup_cache(repo)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
