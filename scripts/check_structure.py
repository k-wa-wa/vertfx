#!/usr/bin/env python3
"""リポジトリの構造（ファイルの大きさと AGENTS.md の手引きのパス）を検査する。"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path, PurePosixPath

DEFAULT_LIMIT = 1000
CODE_EXTS = frozenset({".rs", ".ts", ".tsx", ".css", ".py", ".sh", ".mjs", ".dsp"})

# 既存で 1000 行を超えているファイルの個別上限と理由。
# 上限は導入時点の行数 + 100 行とする。1000 行以下に減ったときや削除されたときは表から外す。
OVERSIZED_ALLOWLIST: dict[str, tuple[int, str]] = {
    "crates/vertfx-dsp/src/nam.rs": (
        1876,
        "未分割（NamModel・パース・WaveNet・LSTM・活性化関数が 1 ファイルに同居）",
    ),
    "src/control/live.rs": (
        1779,
        "未分割（LiveOp・Undo・ライブ操作・編集・足元処理が 1 ファイルに同居）",
    ),
    "src/realtime/looper/mod.rs": (
        1773,
        "音声スレッドの状態遷移 tick_sample と公開型・LooperHandle が同居し、状態遷移を割ると壊しやすい",
    ),
    "src/control/store.rs": (
        1619,
        "未分割（GraphStore の配線操作・プリロード・コマンド送信が 1 ファイルに同居）",
    ),
    "src/realtime/looper/recording.rs": (
        1579,
        "未分割（impl LooperEngine の録音・重ね録り・置換・短押し取り消し等の操作が 1 ファイルに同居）",
    ),
    "crates/vertfx-dsp/src/solver/dk.rs": (
        1507,
        "Dk のニュートン法・継続法・DC 復帰が密結合（Circuit と LU 分解は別型・独立関数だが未分割）",
    ),
    "web/src/App.tsx": (
        1225,
        "未分割（FlowWorkspace・AppContent・App の組み立てが 1 ファイルに同居）",
    ),
    "src/realtime/rig.rs": (
        1193,
        "未分割（Slot・Topo・Rig・ブロック実行・出力処理が 1 ファイルに同居）",
    ),
}

GUIDE_HEADING = "変更先の手引き"
GUIDE_PATH_COLUMN = "見るファイル"

_CFG_TEST_RE = re.compile(r"^cfg\s*\(\s*test\s*\)$")
_MOD_DECL_RE = re.compile(
    r"^(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*(?:\{|;)"
)
_BACKTICK_RE = re.compile(r"`([^`]+)`")
_PAREN_AFTER_RE = re.compile(r"^\s*[（(]([^）)]*)[）)]")
_SEP_CELL_RE = re.compile(r"^:?-{2,}:?$")
_FILENAME_RE = re.compile(r"^[A-Za-z0-9_.-]+\.[A-Za-z0-9]+$")


def is_excluded(rel_path: str) -> bool:
    """行数検査の対象外となるパスかどうかを返す。"""
    p = PurePosixPath(rel_path)
    if p.suffix not in CODE_EXTS:
        return True
    parts = p.parts
    name = p.name

    if "vendor" in parts:
        return True

    # 自動生成ファイル
    if any(parts[i : i + 2] == ("dsp", "gen") for i in range(len(parts) - 1)):
        return True
    if "generated" in parts or ".generated." in name:
        return True

    # テストファイル・Storybook のストーリー
    if "tests" in parts:
        return True
    if name == "tests.rs" or name.endswith("_tests.rs"):
        return True
    if name.startswith("test_") and name.endswith(".py"):
        return True
    if name.endswith(".test.mjs"):
        return True
    if ".stories." in name:
        return True

    return False


def _is_ident_char(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def _skip_rust_non_code(text: str, i: int) -> int | None:
    """コメント・文字列・文字リテラルをスキップし、次の位置を返す。該当しなければ None。"""
    n = len(text)
    ch = text[i]

    # 行コメント
    if ch == "/" and i + 1 < n and text[i + 1] == "/":
        nl = text.find("\n", i + 2)
        return n if nl == -1 else nl + 1

    # ブロックコメント（ネスト対応）
    if ch == "/" and i + 1 < n and text[i + 1] == "*":
        i += 2
        depth = 1
        while i < n and depth > 0:
            if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                depth += 1
                i += 2
            elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                depth -= 1
                i += 2
            else:
                i += 1
        return i

    # 通常文字列・バイト文字列
    if ch == '"' or (ch == "b" and i + 1 < n and text[i + 1] == '"'):
        prev_ok = i == 0 or not _is_ident_char(text[i - 1])
        if ch == '"' or prev_ok:
            i += 2 if ch == "b" else 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                elif text[i] == '"':
                    return i + 1
                else:
                    i += 1
            return n

    # raw string（r"...", r#"..."#, br#"..."#）
    if ch in ("r", "b") and (i == 0 or not _is_ident_char(text[i - 1])):
        j = i
        if ch == "b":
            if j + 1 < n and text[j + 1] == "r":
                j += 1
            else:
                return None
        j += 1
        hashes = 0
        while j < n and text[j] == "#":
            hashes += 1
            j += 1
        if j < n and text[j] == '"':
            closing = '"' + "#" * hashes
            end = text.find(closing, j + 1)
            return n if end == -1 else end + len(closing)

    # 文字リテラル（ライフタイム 'a と区別する）
    if ch == "'":
        if i + 1 < n and text[i + 1] == "\\":
            j = i + 1
            while j < n:
                if text[j] == "\\":
                    j += 2
                elif text[j] == "'":
                    return j + 1
                else:
                    j += 1
            return n
        if i + 2 < n and text[i + 2] == "'":
            return i + 3

    return None


def _line_starts(text: str) -> list[int]:
    starts = [0]
    for idx, ch in enumerate(text):
        if ch == "\n":
            starts.append(idx + 1)
    return starts


def _offset_to_line(starts: list[int], offset: int) -> int:
    """文字オフセットから 0-indexed の行番号を返す。"""
    lo, hi = 0, len(starts) - 1
    while lo < hi:
        mid = (lo + hi + 1) // 2
        if starts[mid] <= offset:
            lo = mid
        else:
            hi = mid - 1
    return lo


def _scan_bracket_end(text: str, open_pos: int) -> int:
    """'[' の位置から対応する ']' の直後の位置を返す。"""
    n = len(text)
    i = open_pos + 1
    depth = 1
    while i < n and depth > 0:
        skipped = _skip_rust_non_code(text, i)
        if skipped is not None:
            i = skipped
            continue
        if text[i] == "[":
            depth += 1
        elif text[i] == "]":
            depth -= 1
        i += 1
    return i


def _scan_brace_end(text: str, open_pos: int) -> int:
    """'{' の位置から対応する '}' の直後の位置を返す。"""
    n = len(text)
    i = open_pos + 1
    depth = 1
    while i < n and depth > 0:
        skipped = _skip_rust_non_code(text, i)
        if skipped is not None:
            i = skipped
            continue
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
        i += 1
    return i


def _parse_trailing_test_mod_start_line(text: str) -> int | None:
    """末尾に連続するトップレベルの #[cfg(test)] mod ... 宣言の開始行（0-indexed）を返す。"""
    n = len(text)
    i = 0
    # (item_start_offset, is_cfg_test_mod)
    items: list[tuple[int, bool]] = []
    pending_start: int | None = None
    pending_has_cfg_test = False

    while i < n:
        ch = text[i]
        if ch.isspace():
            i += 1
            continue

        skipped = _skip_rust_non_code(text, i)
        if skipped is not None:
            i = skipped
            continue

        # 外属性 #[...]（内属性 #![...] はアイテムに紐づけない）
        if ch == "#" and i + 1 < n and text[i + 1] == "[":
            end = _scan_bracket_end(text, i + 1)
            attr_body = text[i + 2 : end - 1].strip() if end > i + 2 else ""
            if pending_start is None:
                pending_start = i
            if _CFG_TEST_RE.match(attr_body):
                pending_has_cfg_test = True
            i = end
            continue

        if ch == "#" and i + 1 < n and text[i + 1] == "!":
            if i + 2 < n and text[i + 2] == "[":
                i = _scan_bracket_end(text, i + 2)
                continue

        # アイテム開始
        item_start = pending_start if pending_start is not None else i
        is_test_mod = False
        if pending_has_cfg_test:
            m = _MOD_DECL_RE.match(text[i:])
            if m:
                is_test_mod = True
                end_char = m.group(0)[-1]
                items.append((item_start, True))
                pending_start = None
                pending_has_cfg_test = False
                if end_char == ";":
                    i += m.end()
                else:
                    i = _scan_brace_end(text, i + m.end() - 1)
                continue

        items.append((item_start, is_test_mod))
        pending_start = None
        pending_has_cfg_test = False

        # このトップレベルアイテムの末尾（深さ 0 の ';' か対応する '}'）まで飛ばす
        brace_depth = 0
        while i < n:
            skipped = _skip_rust_non_code(text, i)
            if skipped is not None:
                i = skipped
                continue
            c = text[i]
            if c == "{":
                brace_depth += 1
                i += 1
            elif c == "}":
                if brace_depth > 0:
                    brace_depth -= 1
                    i += 1
                    if brace_depth == 0:
                        break
                else:
                    i += 1
                    break
            elif c == ";" and brace_depth == 0:
                i += 1
                break
            else:
                i += 1

    # 末尾から連続する #[cfg(test)] mod ... の先頭を返す
    cut_offset: int | None = None
    for item_start, is_test_mod in reversed(items):
        if is_test_mod:
            cut_offset = item_start
        else:
            break

    if cut_offset is None:
        return None
    return _offset_to_line(_line_starts(text), cut_offset)


def count_effective_lines(rel_path: str, text: str) -> int:
    """テストを除いた有効行数を数える。"""
    lines = text.splitlines()
    if rel_path.endswith(".rs"):
        cut = _parse_trailing_test_mod_start_line(text)
        if cut is not None:
            return cut
    return len(lines)


def list_tracked_files(root: Path) -> list[str]:
    """git で管理されているファイル一覧を返す。git が使えない場合は RuntimeError。"""
    try:
        proc = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z"],
            capture_output=True,
            text=True,
            check=False,
        )
    except FileNotFoundError as exc:
        raise RuntimeError(f"git コマンドが見つからない: {exc}") from exc

    if proc.returncode != 0:
        detail = proc.stderr.strip() or f"終了コード {proc.returncode}"
        raise RuntimeError(f"git ls-files の実行に失敗した: {detail}")

    return [p for p in proc.stdout.split("\0") if p]


def check_file_sizes(
    root: Path,
    tracked_files: list[str],
    allowlist: dict[str, tuple[int, str]] | None = None,
    default_limit: int = DEFAULT_LIMIT,
) -> list[str]:
    """対象ファイルの大きさと上限表の整合性を検査し、エラーメッセージのリストを返す。"""
    if allowlist is None:
        allowlist = OVERSIZED_ALLOWLIST

    errors: list[str] = []
    tracked_set = set(tracked_files)

    for rel in sorted(tracked_files):
        if is_excluded(rel):
            continue
        path = root / rel
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8")
        lines = count_effective_lines(rel, text)

        if rel in allowlist:
            limit, _reason = allowlist[rel]
            if lines > limit:
                errors.append(
                    f"{rel}: {lines} 行（上限 {limit} 行）\n"
                    "  大きいファイルは、エージェントが読む量と並行 PR の衝突を増やす。\n"
                    "  今回足した処理を、役割ごとに別ファイルへ移す。\n"
                    "  行数合わせで 1 つの処理を分断しない。分けられないときだけ、\n"
                    "  理由を添えて scripts/check_structure.py の上限を上げる。"
                )
            elif lines <= default_limit:
                errors.append(
                    f"{rel}: {lines} 行（上限表の上限 {limit} 行）\n"
                    f"  {default_limit} 行以下に減った。"
                    "scripts/check_structure.py の上限表から削除する。"
                )
        elif lines > default_limit:
            errors.append(
                f"{rel}: {lines} 行（上限 {default_limit} 行）\n"
                "  大きいファイルは、エージェントが読む量と並行 PR の衝突を増やす。\n"
                "  今回足した処理を、役割ごとに別ファイルへ移す。\n"
                "  行数合わせで 1 つの処理を分断しない。分けられないときだけ、\n"
                "  理由を添えて scripts/check_structure.py の上限表に追加する。"
            )

    for rel in sorted(allowlist):
        if rel not in tracked_set or not (root / rel).is_file():
            errors.append(
                f"{rel}: 上限表のファイルが見つからない\n"
                "  削除または移動された場合は、"
                "scripts/check_structure.py の上限表から削除または更新する。"
            )

    return errors


def _split_md_row(line: str) -> list[str]:
    stripped = line.strip()
    if stripped.startswith("|"):
        stripped = stripped[1:]
    if stripped.endswith("|"):
        stripped = stripped[:-1]
    return [cell.strip() for cell in stripped.split("|")]


def _looks_like_path(token: str) -> bool:
    if not token or "/" not in token:
        return False
    if token.startswith(("http://", "https://", "/")):
        return False
    if any(ch.isspace() for ch in token):
        return False
    return True


def _is_filename_token(token: str) -> bool:
    """拡張子付きのファイル名（例: base.css, Cargo.toml）かを判定する。"""
    if not token or "/" in token or token.startswith("@"):
        return False
    return _FILENAME_RE.match(token) is not None


def _is_subdir_token(token: str) -> bool:
    """ディレクトリ直後の括弧に書いたサブディレクトリ名（例: sub/）かを判定する。"""
    if len(token) < 2 or not token.endswith("/"):
        return False
    if "/" in token[:-1]:
        return False
    if token.startswith(("@", "http://", "https://", "/")):
        return False
    return not any(ch.isspace() for ch in token)


def _extract_paths_from_cell(cell: str) -> list[str]:
    """表のセルからパスを抽出する。ディレクトリの直後の括弧内のファイル名等も結合する。"""
    paths: list[str] = []
    pos = 0
    for match in _BACKTICK_RE.finditer(cell):
        if match.start() < pos:
            continue
        token = match.group(1).strip()
        is_rel_path = _looks_like_path(token)
        if not is_rel_path and not _is_filename_token(token):
            continue
        paths.append(token)
        if is_rel_path and token.endswith("/"):
            paren = _PAREN_AFTER_RE.match(cell[match.end() :])
            if paren:
                pos = match.end() + paren.end()
                for sub in _BACKTICK_RE.finditer(paren.group(1)):
                    name = sub.group(1).strip()
                    if not name:
                        continue
                    if _is_filename_token(name) or _is_subdir_token(name):
                        paths.append(token + name)
                    elif _looks_like_path(name):
                        paths.append(name)
    return paths


def check_guide_paths(root: Path, agents_md: str = "AGENTS.md") -> list[str]:
    """AGENTS.md の「変更先の手引き」表にあるパスが実在するか検査する。"""
    guide_file = root / agents_md
    if not guide_file.is_file():
        return [
            f"{agents_md}: ファイルが見つからない\n"
            "  変更先の手引きの検査対象ファイルが存在しない。"
        ]

    lines = guide_file.read_text(encoding="utf-8").splitlines()
    heading_idx: int | None = None
    heading_re = re.compile(rf"^##\s+{re.escape(GUIDE_HEADING)}\s*$")
    for idx, line in enumerate(lines):
        if heading_re.match(line):
            heading_idx = idx
            break

    if heading_idx is None:
        return [
            f"{agents_md}: 「{GUIDE_HEADING}」の見出しが見つからない\n"
            "  見出しを削除・改名した場合は、scripts/check_structure.py も合わせて更新する。"
        ]

    # 次の ## 見出しまでを切り出し、節内のすべての Markdown 表を集める
    end_idx = len(lines)
    for idx in range(heading_idx + 1, len(lines)):
        if re.match(r"^##\s+", lines[idx]):
            end_idx = idx
            break

    tables: list[list[tuple[int, list[str]]]] = []
    current_table: list[tuple[int, list[str]]] = []
    for idx in range(heading_idx + 1, end_idx):
        stripped = lines[idx].strip()
        if stripped.startswith("|"):
            current_table.append((idx + 1, _split_md_row(stripped)))
        elif current_table:
            tables.append(current_table)
            current_table = []
    if current_table:
        tables.append(current_table)

    if not tables:
        return [
            f"{agents_md}:{heading_idx + 1}: 「{GUIDE_HEADING}」の下に Markdown 表が見つからない\n"
            "  表を削除・変更した場合は、scripts/check_structure.py も合わせて更新する。"
        ]

    errors: list[str] = []
    for table_rows in tables:
        if len(table_rows) < 3 or not all(
            _SEP_CELL_RE.match(c) for c in table_rows[1][1]
        ):
            errors.append(
                f"{agents_md}:{table_rows[0][0]}: 「{GUIDE_HEADING}」の Markdown 表が不正である\n"
                "  表を削除・変更した場合は、scripts/check_structure.py も合わせて更新する。"
            )
            continue

        header = table_rows[0][1]
        if GUIDE_PATH_COLUMN not in header:
            errors.append(
                f"{agents_md}:{table_rows[0][0]}: 表に「{GUIDE_PATH_COLUMN}」列が見つからない\n"
                "  列名を変更した場合は、scripts/check_structure.py も合わせて更新する。"
            )
            continue
        col_idx = header.index(GUIDE_PATH_COLUMN)

        for lineno, row in table_rows[2:]:
            if col_idx >= len(row):
                errors.append(
                    f"{agents_md}:{lineno}: 表の列数が足りない（{len(row)} 列、{col_idx + 1} 列目が必要）\n"
                    f"  {agents_md} の「{GUIDE_HEADING}」の行を区切り文字 `|` を含めて直す。"
                )
                continue
            row_paths = _extract_paths_from_cell(row[col_idx])
            if not row_paths:
                errors.append(
                    f"{agents_md}:{lineno}: 「{GUIDE_PATH_COLUMN}」列からパスを 1 件も抽出できなかった\n"
                    "  バッククォートで囲んだパスを書くか、表の書き方を変えた場合は"
                    " scripts/check_structure.py も合わせて更新する。"
                )
                continue
            for rel in row_paths:
                target = root / rel
                if rel.endswith("/"):
                    ok = target.is_dir()
                    kind = "ディレクトリ"
                else:
                    ok = target.exists()
                    kind = "パス"
                if not ok:
                    errors.append(
                        f"{agents_md}:{lineno}: 手引きの{kind}が見つからない: {rel}\n"
                        f"  {agents_md} の「{GUIDE_HEADING}」にある{kind}が実在しない。\n"
                        "  移動・削除に合わせて正しいパスへ直す。"
                    )

    return errors


def check_all(root: Path) -> list[str]:
    """すべての構造検査を実行し、エラーメッセージのリストを返す。"""
    errors: list[str] = []
    try:
        tracked = list_tracked_files(root)
    except RuntimeError as exc:
        errors.append(str(exc))
    else:
        errors.extend(check_file_sizes(root, tracked))

    errors.extend(check_guide_paths(root))
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="リポジトリの構造を検査する。")
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="検査対象のリポジトリルート",
    )
    args = parser.parse_args(argv)

    errors = check_all(args.root.resolve())
    if errors:
        for err in errors:
            print(err, file=sys.stderr)
            print(file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
