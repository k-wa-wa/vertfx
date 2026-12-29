#!/usr/bin/env python3
"""check_structure.py の単体テスト。"""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import check_structure  # noqa: E402


class ExclusionTest(unittest.TestCase):
    def test_excludes_tests_generated_vendor_and_stories(self) -> None:
        excluded = [
            "tests/foo.rs",
            "crates/vertfx-dsp/tests/spice_ts808.rs",
            "src/server/tests.rs",
            "src/realtime/looper/matrix_tests.rs",
            "scripts/test_check_structure.py",
            "web/src/thermal.test.mjs",
            "web/src/stories/TopBar.stories.tsx",
            "dsp/gen/foo.dsp",
            "web/src/i18n/generated/messageArgs.ts",
            "web/src/catalog.generated.ts",
            "vendor/cpal/src/lib.rs",
            "docs/readme.md",
        ]
        for rel in excluded:
            with self.subTest(rel=rel):
                self.assertTrue(check_structure.is_excluded(rel))

    def test_includes_regular_code_files(self) -> None:
        included = [
            "src/control/live.rs",
            "web/src/App.tsx",
            "web/src/styles/base.css",
            "scripts/check_structure.py",
            "scripts/check.sh",
            "tools/storybook-gallery/lib.mjs",
            "resources/gear/bd2/bd2_core.dsp",
        ]
        for rel in included:
            with self.subTest(rel=rel):
                self.assertFalse(check_structure.is_excluded(rel))


class RustLineCountTest(unittest.TestCase):
    def test_excludes_trailing_inline_test_module(self) -> None:
        body = "\n".join(f"fn f{i}() {{}}" for i in range(950))
        tests = "\n".join(f"    #[test] fn t{i}() {{}}" for i in range(200))
        src = f"{body}\n\n#[cfg(test)]\nmod tests {{\n{tests}\n}}\n"
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 951)

    def test_excludes_trailing_external_test_mods(self) -> None:
        src = "fn a() {}\n\n#[cfg(test)]\nmod matrix_tests;\n#[cfg(test)]\nmod tests;\n"
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 2)

    def test_does_not_stop_at_cfg_test_use_or_fn(self) -> None:
        src = (
            "#[cfg(test)]\n"
            "use std::fmt;\n"
            "fn a() {}\n"
            "#[cfg(test)]\n"
            "fn helper() {}\n"
            "fn b() {}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    #[test]\n"
            "    fn t() {}\n"
            "}\n"
        )
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 6)

    def test_does_not_stop_at_cfg_test_mod_before_prod_code(self) -> None:
        src = (
            "fn a() {}\n"
            "#[cfg(test)]\n"
            "mod early_tests {\n"
            "    fn helper() {}\n"
            "}\n"
            "fn b() {}\n"
        )
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 6)

    def test_handles_escaped_backslash_char_literal(self) -> None:
        src = (
            "fn esc(c: char) -> bool {\n"
            "    matches!(c, '\\\\' | ';')\n"
            "}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn t() {}\n"
            "}\n"
        )
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 3)

    def test_ignores_cfg_test_in_comments_and_strings(self) -> None:
        src = (
            '// #[cfg(test)]\n'
            'fn s() -> &\'static str { "#[cfg(test)] mod fake {" }\n'
            '#[cfg(test)]\n'
            'mod tests {\n'
            '    fn t() {}\n'
            '}\n'
        )
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 2)

    def test_growing_inline_tests_does_not_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            p = root / "src" / "sample.rs"
            p.parent.mkdir(parents=True)
            body = "\n".join(f"fn f{i}() {{}}" for i in range(100))
            tests = "\n".join(f"    #[test] fn t{i}() {{}}" for i in range(1200))
            p.write_text(f"{body}\n\n#[cfg(test)]\nmod tests {{\n{tests}\n}}\n", encoding="utf-8")
            errors = check_structure.check_file_sizes(root, ["src/sample.rs"], allowlist={})
            self.assertEqual(errors, [])


class FileSizeCheckTest(unittest.TestCase):
    def test_new_file_over_limit_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            p = root / "src" / "big.rs"
            p.parent.mkdir(parents=True)
            p.write_text("\n".join(f"fn f{i}() {{}}" for i in range(1001)) + "\n", encoding="utf-8")
            errors = check_structure.check_file_sizes(root, ["src/big.rs"], allowlist={})
            self.assertEqual(len(errors), 1)
            self.assertIn("src/big.rs: 1001 行（上限 1000 行）", errors[0])

    def test_allowlisted_file_over_limit_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            p = root / "src" / "legacy.rs"
            p.parent.mkdir(parents=True)
            p.write_text("\n".join(f"fn f{i}() {{}}" for i in range(1201)) + "\n", encoding="utf-8")
            allow = {"src/legacy.rs": (1200, "未分割")}
            errors = check_structure.check_file_sizes(root, ["src/legacy.rs"], allowlist=allow)
            self.assertEqual(len(errors), 1)
            self.assertIn("src/legacy.rs: 1201 行（上限 1200 行）", errors[0])

    def test_allowlisted_file_at_or_under_default_limit_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            p = root / "src" / "shrunk.rs"
            p.parent.mkdir(parents=True)
            p.write_text("\n".join(f"fn f{i}() {{}}" for i in range(1000)) + "\n", encoding="utf-8")
            allow = {"src/shrunk.rs": (1200, "未分割")}
            errors = check_structure.check_file_sizes(root, ["src/shrunk.rs"], allowlist=allow)
            self.assertEqual(len(errors), 1)
            self.assertIn("上限表から削除", errors[0])

    def test_allowlisted_missing_file_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            allow = {"src/gone.rs": (1200, "未分割")}
            errors = check_structure.check_file_sizes(root, [], allowlist=allow)
            self.assertEqual(len(errors), 1)
            self.assertIn("src/gone.rs", errors[0])
            self.assertIn("見つからない", errors[0])

    def test_reports_all_violations_without_stopping_at_first(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("a.rs", "b.rs"):
                p = root / "src" / name
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text("\n".join(f"fn f{i}() {{}}" for i in range(1005)) + "\n", encoding="utf-8")
            allow = {"src/gone.rs": (1200, "未分割")}
            errors = check_structure.check_file_sizes(
                root, ["src/a.rs", "src/b.rs"], allowlist=allow
            )
            self.assertEqual(len(errors), 3)


class GuidePathsTest(unittest.TestCase):
    def _write_agents(self, root: Path, content: str) -> None:
        (root / "AGENTS.md").write_text(content, encoding="utf-8")

    def test_valid_paths_including_parenthesized_children_pass(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "web/src/styles").mkdir(parents=True)
            (root / "web/src/style.css").write_text("", encoding="utf-8")
            (root / "web/src/styles/base.css").write_text("", encoding="utf-8")
            (root / "web/src/styles/topbar.css").write_text("", encoding="utf-8")
            (root / "src/realtime/looper").mkdir(parents=True)
            (root / "src/realtime/looper/recording.rs").write_text("", encoding="utf-8")
            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| CSS（`@import`） | `web/src/style.css`（`@import` 順）と `web/src/styles/`（`base.css`・`topbar.css`） |\n"
                "| 録音（`exec_action`） | `src/realtime/looper/recording.rs` |\n",
            )
            self.assertEqual(check_structure.check_guide_paths(root), [])

    def test_missing_path_and_parenthesized_child_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "web/src/styles").mkdir(parents=True)
            (root / "web/src/styles/base.css").write_text("", encoding="utf-8")
            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| CSS | `web/src/styles/`（`base.css`・`missing.css`） |\n"
                "| 処理（`exec_action`） | `src/no_such.rs` |\n",
            )
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 2)
            self.assertIn("web/src/styles/missing.css", errors[0])
            self.assertIn("src/no_such.rs", errors[1])

    def test_missing_heading_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._write_agents(root, "# 別の見出し\n\n本文\n")
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 1)
            self.assertIn("変更先の手引き", errors[0])

    def test_missing_table_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._write_agents(root, "## 変更先の手引き\n\n表がない。\n")
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 1)
            self.assertIn("Markdown 表が見つからない", errors[0])

    def test_ignores_code_names_in_parens_and_extracts_no_false_positives(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src/server").mkdir(parents=True)
            (root / "src/server/commands.rs").write_text("", encoding="utf-8")
            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| 操作（`Command`・`state_json`） | `src/server/commands.rs`（`exec_action`・`@import`） |\n",
            )
            self.assertEqual(check_structure.check_guide_paths(root), [])


class GitFailureTest(unittest.TestCase):
    def test_fails_when_git_missing(self) -> None:
        with mock.patch.object(
            subprocess, "run", side_effect=FileNotFoundError("git not found")
        ):
            with self.assertRaises(RuntimeError):
                check_structure.list_tracked_files(Path("."))

    def test_fails_when_not_a_git_repo(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "AGENTS.md").write_text(
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| x | `a/b.rs` |\n",
                encoding="utf-8",
            )
            errors = check_structure.check_all(root)
            self.assertTrue(any("git ls-files" in e for e in errors))
            # 最初の 1 件で止めず手引きの検査も走ること
            self.assertTrue(any("a/b.rs" in e for e in errors))


if __name__ == "__main__":
    unittest.main()
