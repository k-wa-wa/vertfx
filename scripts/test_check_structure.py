#!/usr/bin/env python3
"""check_structure.py の単体テスト。"""

from __future__ import annotations

import contextlib
import io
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
            '/* #[cfg(test)] /* } */ mod fake { */\n'
            'fn s() -> &\'static str { "#[cfg(test)] mod fake {" }\n'
            'fn r() -> &\'static str { r#"#[cfg(test)] mod fake {"# }\n'
            '#[cfg(test)]\n'
            'mod tests {\n'
            '    fn t() {}\n'
            '}\n'
        )
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 4)

    def test_raw_string_and_nested_block_comment_do_not_break_depth(self) -> None:
        src = (
            'fn a() {\n'
            '    let _x = r#"{"#;\n'
            '    /* { /* } */ { */\n'
            '}\n'
            '#[cfg(test)]\n'
            'mod tests {\n'
            '    fn t() {}\n'
            '}\n'
        )
        self.assertEqual(check_structure.count_effective_lines("src/a.rs", src), 4)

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
    def test_new_file_at_exact_limit_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            p = root / "src" / "exact.rs"
            p.parent.mkdir(parents=True)
            p.write_text("\n".join(f"fn f{i}() {{}}" for i in range(1000)) + "\n", encoding="utf-8")
            errors = check_structure.check_file_sizes(root, ["src/exact.rs"], allowlist={})
            self.assertEqual(errors, [])

    def test_allowlisted_file_at_exact_limit_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            p = root / "src" / "legacy.rs"
            p.parent.mkdir(parents=True)
            p.write_text("\n".join(f"fn f{i}() {{}}" for i in range(1200)) + "\n", encoding="utf-8")
            allow = {"src/legacy.rs": (1200, "未分割")}
            errors = check_structure.check_file_sizes(root, ["src/legacy.rs"], allowlist=allow)
            self.assertEqual(errors, [])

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
            (root / "web/src/styles/sub").mkdir(parents=True)
            (root / "web/src/styles/base.css").write_text("", encoding="utf-8")
            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| 操作（`Command`・`state_json`） | `src/server/commands.rs`（`exec_action`・`@import`） |\n"
                "| CSS | `web/src/styles/`（`base.css`・`sub/`・`exec_action`・`@import`・`Command`） |\n",
            )
            self.assertEqual(check_structure.check_guide_paths(root), [])

    def test_checks_rows_without_trailing_pipe_and_multiple_tables(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir(parents=True)
            (root / "src/ok.rs").write_text("", encoding="utf-8")
            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| 1 | `src/missing1.rs`\n"
                "| 2 | `src/missing2.rs` |\n\n"
                "説明文\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| 3 | `src/missing3.rs` |\n"
                "| 4 | `src/ok.rs` |\n",
            )
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 3)
            self.assertIn("src/missing1.rs", errors[0])
            self.assertIn("src/missing2.rs", errors[1])
            self.assertIn("src/missing3.rs", errors[2])

    def test_short_row_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| 列不足のみ |\n",
            )
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 1)
            self.assertIn("列数が足りない", errors[0])

    def test_root_filename_and_unquoted_path_row_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "Cargo.toml").write_text("", encoding="utf-8")
            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 見るファイル |\n"
                "| :-- | :-- |\n"
                "| 実在直下 | `Cargo.toml` |\n"
                "| 不在直下 | `nofile.toml` |\n"
                "| バッククォート忘れ | src/none.rs |\n",
            )
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 2)
            self.assertIn("nofile.toml", errors[0])
            self.assertIn("パスを 1 件も抽出できなかった", errors[1])

    def test_missing_column_and_missing_agents_md_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 1)
            self.assertIn("AGENTS.md", errors[0])

            self._write_agents(
                root,
                "## 変更先の手引き\n\n"
                "| 直すもの | 場所 |\n"
                "| :-- | :-- |\n"
                "| a | `src/a.rs` |\n",
            )
            errors = check_structure.check_guide_paths(root)
            self.assertEqual(len(errors), 1)
            self.assertIn("見るファイル", errors[0])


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


class MainExitCodeTest(unittest.TestCase):
    def _init_repo(self, root: Path) -> None:
        subprocess.run(["git", "init", "-q", str(root)], check=True)
        (root / "src").mkdir(parents=True)
        (root / "src/ok.rs").write_text("fn ok() {}\n", encoding="utf-8")
        (root / "AGENTS.md").write_text(
            "## 変更先の手引き\n\n"
            "| 直すもの | 見るファイル |\n"
            "| :-- | :-- |\n"
            "| ok | `src/ok.rs` |\n",
            encoding="utf-8",
        )
        subprocess.run(["git", "-C", str(root), "add", "."], check=True)

    def test_main_returns_zero_when_clean(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._init_repo(root)
            err = io.StringIO()
            with (
                mock.patch.object(check_structure, "OVERSIZED_ALLOWLIST", {}),
                contextlib.redirect_stderr(err),
            ):
                code = check_structure.main(["--root", str(root)])
            self.assertEqual(code, 0)
            self.assertEqual(err.getvalue(), "")

    def test_main_returns_one_when_violations_exist(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._init_repo(root)
            (root / "src/huge.rs").write_text(
                "\n".join(f"fn f{i}() {{}}" for i in range(1001)) + "\n", encoding="utf-8"
            )
            subprocess.run(["git", "-C", str(root), "add", "src/huge.rs"], check=True)
            err = io.StringIO()
            with (
                mock.patch.object(check_structure, "OVERSIZED_ALLOWLIST", {}),
                contextlib.redirect_stderr(err),
            ):
                code = check_structure.main(["--root", str(root)])
            self.assertEqual(code, 1)
            self.assertIn("src/huge.rs: 1001 行（上限 1000 行）", err.getvalue())


if __name__ == "__main__":
    unittest.main()
