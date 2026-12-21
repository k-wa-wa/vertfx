#!/usr/bin/env python3
"""ci_publish_cache.py と ci_cleanup_cache.py の単体テスト。"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import ci_cleanup_cache  # noqa: E402
import ci_publish_cache  # noqa: E402


class UploadAssetTest(unittest.TestCase):
    def test_upload_asset_succeeds(self) -> None:
        ok = subprocess.CompletedProcess(["gh"], 0, stdout="", stderr="")
        with mock.patch.object(ci_publish_cache, "run", return_value=ok):
            ci_publish_cache.upload_asset(Path("/tmp/example.narinfo"))

    def test_upload_asset_skips_422_already_exists_output(self) -> None:
        dup = subprocess.CompletedProcess(
            ["gh"],
            1,
            stdout="",
            stderr=(
                "HTTP 422: Validation Failed "
                "(https://uploads.github.com/repos/k-wa-wa/vertfx/releases/481356500/assets?name=dup.narinfo)\n"
                "ReleaseAsset.name already exists\n"
            ),
        )
        with mock.patch.object(ci_publish_cache, "run", return_value=dup):
            ci_publish_cache.upload_asset(Path("/tmp/dup.narinfo"))

    def test_upload_asset_skips_precheck_already_exists_output(self) -> None:
        dup = subprocess.CompletedProcess(
            ["gh"],
            1,
            stdout="",
            stderr="asset under the same name already exists: [dup.narinfo]\n",
        )
        with mock.patch.object(ci_publish_cache, "run", return_value=dup):
            ci_publish_cache.upload_asset(Path("/tmp/dup.narinfo"))

    def test_upload_asset_fails_when_duplicate_name_differs(self) -> None:
        other = subprocess.CompletedProcess(
            ["gh"],
            1,
            stdout="",
            stderr="asset under the same name already exists: [other.narinfo]\n",
        )
        with mock.patch.object(ci_publish_cache, "run", return_value=other):
            with self.assertRaises(RuntimeError):
                ci_publish_cache.upload_asset(Path("/tmp/dup.narinfo"))

    def test_upload_asset_fails_on_limit_exceeded_422(self) -> None:
        limit_err = subprocess.CompletedProcess(
            ["gh"],
            1,
            stdout="",
            stderr="HTTP 422: Validation Failed (Cannot have more than 1000 assets)",
        )
        with mock.patch.object(ci_publish_cache, "run", return_value=limit_err):
            with self.assertRaises(RuntimeError):
                ci_publish_cache.upload_asset(Path("/tmp/channel-master-abc.json"))

    def test_upload_asset_fails_on_generic_error(self) -> None:
        err = subprocess.CompletedProcess(
            ["gh"],
            1,
            stdout="",
            stderr="HTTP 500: Internal Server Error",
        )
        with mock.patch.object(ci_publish_cache, "run", return_value=err):
            with self.assertRaises(RuntimeError):
                ci_publish_cache.upload_asset(Path("/tmp/example.nar.zst"))


class CollectUploadFilesTest(unittest.TestCase):
    def test_collect_upload_files_orders_nar_before_narinfo_and_channel_last(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            upload_dir = Path(tmp)
            channel_name = "channel-master-1234567.json"
            for name in (
                "000.narinfo",
                "zzz.nar.zst",
                channel_name,
                "000.nar.zst",
                "nix-cache-info",
                "already.narinfo",
            ):
                (upload_dir / name).write_text("dummy", encoding="utf-8")

            files = ci_publish_cache.collect_upload_files(
                upload_dir,
                existing_assets={"already.narinfo"},
                channel_filename=channel_name,
            )
            self.assertEqual(
                [p.name for p in files],
                [
                    "000.nar.zst",
                    "zzz.nar.zst",
                    "000.narinfo",
                    "nix-cache-info",
                    channel_name,
                ],
            )


class PublishCacheTest(unittest.TestCase):
    def _dummy_stage(
        self,
        *,
        work_dir: Path,
        key_file: Path,
        closure: list[str],
        to_upload_paths: list[str],
        existing_assets: set[str],
        channel_filename: str,
        channel_body: dict[str, object],
    ) -> list[Path]:
        out_dir = work_dir / "staged"
        out_dir.mkdir(exist_ok=True)
        for existing in out_dir.iterdir():
            existing.unlink()
        for p in to_upload_paths:
            h = ci_publish_cache.store_hash(p)
            for name in (f"{h}.narinfo", f"{h}.nar.zst"):
                if name not in existing_assets:
                    (out_dir / name).write_text("dummy", encoding="utf-8")
        if "nix-cache-info" not in existing_assets:
            (out_dir / "nix-cache-info").write_text("dummy", encoding="utf-8")
        if channel_filename not in existing_assets:
            (out_dir / channel_filename).write_text(json.dumps(channel_body), encoding="utf-8")
        return ci_publish_cache.collect_upload_files(out_dir, existing_assets, channel_filename)

    def test_publish_skips_cleanup_below_threshold(self) -> None:
        existing = {f"old-{i}.narinfo" for i in range(800)} | {"nix-cache-info"}
        closure = ["/nix/store/aaa-pkg"]
        cleanup_calls: list[str] = []
        uploaded: list[str] = []

        rc = ci_publish_cache.publish_cache(
            repo="k-wa-wa/vertfx",
            default_branch="master",
            toplevel=closure[0],
            commit="deadbeef",
            event_name="push",
            pr_number_raw="",
            pr_title="",
            signing_key="vertfx-cache-1:dummy",
            cleanup_fn=lambda repo: cleanup_calls.append(repo),
            stage_fn=self._dummy_stage,
            upload_fn=lambda path: uploaded.append(path.name),
            list_assets_fn=lambda _repo, _rid: set(existing),
            ensure_release_fn=lambda _repo, _branch: 123,
            closure_fn=lambda _toplevel: closure,
            missing_public_fn=lambda paths: list(paths),
        )

        self.assertEqual(rc, 0)
        self.assertEqual(cleanup_calls, [])
        self.assertEqual(
            uploaded,
            ["aaa.nar.zst", "aaa.narinfo", "channel-master-deadbeef.json"],
        )

    def test_publish_runs_cleanup_and_recomputes_when_above_threshold(self) -> None:
        # 既存 897 件 + 新規見込み 5 件 (b:2 + nix-cache-info:1 + channel:1 = 4, 897+4=901 > 900)
        before_assets = {f"old-{i}.narinfo" for i in range(896)} | {"aaa.narinfo"}
        # 片付けで old-* が大量に消えるとともに、未参照だった aaa.narinfo も消えたとする
        after_assets = {f"kept-{i}.narinfo" for i in range(700)}
        asset_snapshots = [set(before_assets), set(after_assets)]
        cleanup_calls: list[str] = []
        staged_paths_history: list[list[str]] = []
        uploaded: list[str] = []

        def fake_list_assets(_repo: str, _rid: int) -> set[str]:
            idx = 0 if not cleanup_calls else 1
            return set(asset_snapshots[idx])

        def recording_stage(**kwargs: object) -> list[Path]:
            staged_paths_history.append(list(kwargs["to_upload_paths"]))  # type: ignore[arg-type]
            return self._dummy_stage(**kwargs)  # type: ignore[arg-type]

        rc = ci_publish_cache.publish_cache(
            repo="k-wa-wa/vertfx",
            default_branch="master",
            toplevel="/nix/store/bbb-top",
            commit="cafe1234",
            event_name="pull_request",
            pr_number_raw="43",
            pr_title="test",
            signing_key="vertfx-cache-1:dummy",
            cleanup_fn=lambda repo: cleanup_calls.append(repo),
            stage_fn=recording_stage,
            upload_fn=lambda path: uploaded.append(path.name),
            list_assets_fn=fake_list_assets,
            ensure_release_fn=lambda _repo, _branch: 123,
            closure_fn=lambda _toplevel: ["/nix/store/aaa-dep", "/nix/store/bbb-top"],
            missing_public_fn=lambda paths: list(paths),
        )

        self.assertEqual(rc, 0)
        self.assertEqual(cleanup_calls, ["k-wa-wa/vertfx"])
        # 片付け後に再計算されたため aaa-dep もアップロード対象に含まれている
        self.assertEqual(
            staged_paths_history,
            [["/nix/store/aaa-dep", "/nix/store/bbb-top"]],
        )
        self.assertIn("aaa.narinfo", uploaded)
        self.assertIn("bbb.narinfo", uploaded)
        self.assertEqual(uploaded[-1], "channel-pr-43-cafe1234.json")

    def test_publish_runs_cleanup_when_actual_staged_exceeds_threshold(self) -> None:
        # 概算は 895 + 1 (channel) = 896 <= 900 だが、stage_fn が 10 ファイル返す想定
        before_assets = {f"old-{i}.narinfo" for i in range(894)} | {"nix-cache-info"}
        after_assets = {f"kept-{i}.narinfo" for i in range(700)} | {"nix-cache-info"}
        cleanup_calls: list[str] = []
        uploaded: list[str] = []

        def fake_list_assets(_repo: str, _rid: int) -> set[str]:
            return set(after_assets if cleanup_calls else before_assets)

        def many_files_stage(**kwargs: object) -> list[Path]:
            work_dir: Path = kwargs["work_dir"]  # type: ignore[assignment]
            out_dir = work_dir / "many"
            out_dir.mkdir(exist_ok=True)
            files = []
            for i in range(10):
                p = out_dir / f"extra-{i}.narinfo"
                p.write_text("dummy", encoding="utf-8")
                files.append(p)
            return files

        rc = ci_publish_cache.publish_cache(
            repo="k-wa-wa/vertfx",
            default_branch="master",
            toplevel="/nix/store/bbb-top",
            commit="abcd1234",
            event_name="push",
            pr_number_raw="",
            pr_title="",
            signing_key="vertfx-cache-1:dummy",
            cleanup_fn=lambda repo: cleanup_calls.append(repo),
            stage_fn=many_files_stage,
            upload_fn=lambda path: uploaded.append(path.name),
            list_assets_fn=fake_list_assets,
            ensure_release_fn=lambda _repo, _branch: 123,
            closure_fn=lambda _toplevel: ["/nix/store/bbb-top"],
            missing_public_fn=lambda _paths: [],
        )

        self.assertEqual(rc, 0)
        self.assertEqual(cleanup_calls, ["k-wa-wa/vertfx"])
        self.assertEqual(len(uploaded), 10)

    def test_publish_aborts_without_upload_when_over_1000_after_cleanup(self) -> None:
        # 片付け後も 995 件残り、新規 6 件（995 + 6 = 1001 > 1000）となるケース
        assets = {f"kept-{i}.narinfo" for i in range(994)} | {"nix-cache-info"}
        cleanup_calls: list[str] = []
        uploaded: list[str] = []

        with self.assertRaises(RuntimeError) as ctx:
            ci_publish_cache.publish_cache(
                repo="k-wa-wa/vertfx",
                default_branch="master",
                toplevel="/nix/store/ccc-top",
                commit="99999999",
                event_name="push",
                pr_number_raw="",
                pr_title="",
                signing_key="vertfx-cache-1:dummy",
                cleanup_fn=lambda repo: cleanup_calls.append(repo),
                stage_fn=self._dummy_stage,
                upload_fn=lambda path: uploaded.append(path.name),
                list_assets_fn=lambda _repo, _rid: set(assets),
                ensure_release_fn=lambda _repo, _branch: 123,
                closure_fn=lambda _toplevel: [
                    "/nix/store/aaa-1",
                    "/nix/store/bbb-2",
                    "/nix/store/ccc-top",
                ],
                missing_public_fn=lambda paths: list(paths),
            )

        self.assertIn("1000", str(ctx.exception))
        self.assertEqual(cleanup_calls, ["k-wa-wa/vertfx"])
        self.assertEqual(uploaded, [])

    def test_publish_allows_exact_1000_assets(self) -> None:
        # 片付け後 995 件 + 新規 5 件 (2*2 + channel 1) = ちょうど 1000 件
        assets = {f"kept-{i}.narinfo" for i in range(994)} | {"nix-cache-info"}
        cleanup_calls: list[str] = []
        uploaded: list[str] = []

        rc = ci_publish_cache.publish_cache(
            repo="k-wa-wa/vertfx",
            default_branch="master",
            toplevel="/nix/store/bbb-top",
            commit="1000aaaa",
            event_name="push",
            pr_number_raw="",
            pr_title="",
            signing_key="vertfx-cache-1:dummy",
            cleanup_fn=lambda repo: cleanup_calls.append(repo),
            stage_fn=self._dummy_stage,
            upload_fn=lambda path: uploaded.append(path.name),
            list_assets_fn=lambda _repo, _rid: set(assets),
            ensure_release_fn=lambda _repo, _branch: 123,
            closure_fn=lambda _toplevel: ["/nix/store/aaa-1", "/nix/store/bbb-top"],
            missing_public_fn=lambda paths: list(paths),
        )

        self.assertEqual(rc, 0)
        self.assertEqual(cleanup_calls, ["k-wa-wa/vertfx"])
        self.assertEqual(len(uploaded), 5)


class CleanupCacheTest(unittest.TestCase):
    def test_cleanup_preserves_rules_and_deletes_closed_pr_and_old_unreferenced(self) -> None:
        now = datetime(2026, 12, 21, 12, 0, 0, tzinfo=timezone.utc)

        def iso(delta: timedelta) -> str:
            return (now - delta).strftime("%Y-%m-%dT%H:%M:%SZ")

        def make_asset(asset_id: int, name: str, age: timedelta) -> dict[str, object]:
            return {
                "id": asset_id,
                "name": name,
                "created_at": iso(age),
                "updated_at": iso(age),
                "browser_download_url": f"https://example.test/{name}",
            }

        assets = [
            make_asset(1, "nix-cache-info", timedelta(days=10)),
            # master: 最新 3 件は古くても保持、4 件目は 1 日以上前なので削除
            make_asset(2, "channel-master-4444444.json", timedelta(hours=1)),
            make_asset(3, "channel-master-3333333.json", timedelta(days=2)),
            make_asset(4, "channel-master-2222222.json", timedelta(days=3)),
            make_asset(5, "channel-master-1111111.json", timedelta(days=4)),
            # 開いている PR #43: 最新 1 件は 2 日前でも保持
            make_asset(6, "channel-pr-43-bbbbbbb.json", timedelta(days=2)),
            # 開いている PR #44: 最新 1 件だけ保持し、古い方は直近でも削除
            make_asset(7, "channel-pr-44-bbbbbbb.json", timedelta(minutes=5)),
            make_asset(17, "channel-pr-44-aaaaaaa.json", timedelta(minutes=20)),
            # 閉じた PR #42: 1 時間前でも即削除
            make_asset(8, "channel-pr-42-ccccccc.json", timedelta(hours=1)),
            # 到達可能なストアパス（2 日前でも保持）
            make_asset(9, "top4.narinfo", timedelta(days=2)),
            make_asset(10, "top4.nar.zst", timedelta(days=2)),
            make_asset(11, "pr43.narinfo", timedelta(days=2)),
            make_asset(12, "pr43.nar.zst", timedelta(days=2)),
            # 未参照だが 1 時間以内（別のブランチがアップロード中かもしれないので保持）
            make_asset(13, "recent-unref.narinfo", timedelta(minutes=50)),
            make_asset(14, "recent-unref.nar.zst", timedelta(minutes=50)),
            # 未参照かつ 1 時間以上前（削除）
            make_asset(15, "old-unref.narinfo", timedelta(minutes=70)),
            make_asset(16, "old-unref.nar.zst", timedelta(minutes=70)),
        ]

        downloads = {
            "https://example.test/channel-master-4444444.json": json.dumps(
                {"toplevel": "/nix/store/top4-x"}
            ),
            "https://example.test/channel-master-3333333.json": json.dumps(
                {"toplevel": "/nix/store/top4-x"}
            ),
            "https://example.test/channel-master-2222222.json": json.dumps(
                {"toplevel": "/nix/store/top4-x"}
            ),
            "https://example.test/channel-pr-43-bbbbbbb.json": json.dumps(
                {"toplevel": "/nix/store/pr43-x"}
            ),
            "https://example.test/channel-pr-44-bbbbbbb.json": json.dumps(
                {"toplevel": "/nix/store/pr43-x"}
            ),
            "https://example.test/top4.narinfo": "URL: top4.nar.zst\nReferences:\n",
            "https://example.test/pr43.narinfo": "URL: pr43.nar.zst\nReferences:\n",
            "https://example.test/recent-unref.narinfo": "URL: recent-unref.nar.zst\nReferences:\n",
            "https://example.test/old-unref.narinfo": "URL: old-unref.nar.zst\nReferences:\n",
        }

        deleted: list[str] = []

        def fake_paginated(path: str) -> list[dict]:
            if "/assets" in path:
                return assets
            if "/pulls" in path:
                return [{"number": 43}, {"number": 44}]
            raise AssertionError(f"unexpected path: {path}")

        rel_ok = subprocess.CompletedProcess(["gh"], 0, stdout=json.dumps({"id": 999}), stderr="")
        with (
            mock.patch.object(ci_cleanup_cache.subprocess, "run", return_value=rel_ok),
            mock.patch.object(ci_cleanup_cache, "gh_api_paginated", side_effect=fake_paginated),
            mock.patch.object(
                ci_cleanup_cache, "download_text", side_effect=lambda url: downloads[url]
            ),
            mock.patch.object(
                ci_cleanup_cache,
                "delete_asset",
                side_effect=lambda _repo, _aid, name: deleted.append(name),
            ),
        ):
            result = ci_cleanup_cache.cleanup_cache("k-wa-wa/vertfx", now=now)

        self.assertEqual(
            set(deleted),
            {
                "channel-master-1111111.json",
                "channel-pr-44-aaaaaaa.json",
                "channel-pr-42-ccccccc.json",
                "old-unref.narinfo",
                "old-unref.nar.zst",
            },
        )
        self.assertEqual(result.before_count, len(assets))
        self.assertEqual(result.deleted_count, 5)
        self.assertEqual(result.remaining_count, len(assets) - 5)


if __name__ == "__main__":
    unittest.main()
