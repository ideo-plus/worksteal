"""手書き Lean 4 証明ファイルから、信頼を逃がす構文を検出する（ゼロゲート 4）。

コメント（`--` と入れ子の `/- ... -/`）と文字列リテラルの中身を空白に置き換えてから照合するため、
説明文中の語には反応せず、同じ行に doc コメントがある宣言も検出できる。行番号は保つ。

終了コード：0 = 該当なし、1 = 禁止構文あり、2 = 検査不能（パスがない・読めない・対象 0 件）。
"""

import re
import sys
from pathlib import Path

FORBIDDEN = [
    ("sorry/admit/native_decide", re.compile(r"\b(sorry|admit|native_decide)\b")),
    # 宣言キーワードとしての axiom / opaque を、行頭・修飾子・同じ行の前置きに関係なく検出する。
    (
        "axiom/opaque declaration",
        re.compile(r"(?<![\w.'])(axiom|opaque)(?![\w'])"),
    ),
    ("implemented_by/extern", re.compile(r"@\[\s*(implemented_by|extern)\b")),
    ("debug.skipKernelTC", re.compile(r"debug\.skipKernelTC")),
    (
        "warningAsError false",
        re.compile(r"set_option\s+warningAsError\s+false\b"),
    ),
    (
        "linter suppression",
        re.compile(r"set_option\s+linter\.\S+\s+false\b"),
    ),
]

IDENT_CHAR = re.compile(r"[\w'.!?]")


def mask_comments_and_strings(text: str) -> str:
    """コメントと文字列リテラルの中身を空白にする（改行は残す）。"""
    out = []
    i = 0
    depth = 0
    n = len(text)
    while i < n:
        c = text[i]
        if depth > 0:
            if text.startswith("/-", i):
                depth += 1
                out.append("  ")
                i += 2
            elif text.startswith("-/", i):
                depth -= 1
                out.append("  ")
                i += 2
            else:
                out.append("\n" if c == "\n" else " ")
                i += 1
        elif text.startswith("/-", i):
            depth = 1
            out.append("  ")
            i += 2
        elif text.startswith("--", i):
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
        elif c == '"':
            out.append(" ")
            i += 1
            while i < n and text[i] != '"':
                if text[i] == "\\" and i + 1 < n:
                    out.append("  ")
                    i += 2
                    continue
                out.append("\n" if text[i] == "\n" else " ")
                i += 1
            out.append(" ")
            i += 1
        elif c == "'" and not (i > 0 and IDENT_CHAR.match(text[i - 1])):
            literal = re.match(r"'(\\.|[^\\'\n])'", text[i:])
            if literal:
                out.append(" " * len(literal.group(0)))
                i += len(literal.group(0))
            else:
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def lean_files(paths):
    files = []
    for raw in paths:
        path = Path(raw)
        if path.is_dir():
            files.extend(sorted(path.rglob("*.lean")))
        elif path.is_file():
            files.append(path)
        else:
            raise FileNotFoundError(raw)
    return files


def main(argv) -> int:
    try:
        files = lean_files(argv)
        if not files:
            print("ERROR: no Lean proof files to scan.", file=sys.stderr)
            return 2
        hits = []
        for path in files:
            masked = mask_comments_and_strings(path.read_text(encoding="utf-8"))
            for lineno, line in enumerate(masked.splitlines(), start=1):
                for label, pattern in FORBIDDEN:
                    if pattern.search(line):
                        hits.append(f"{path}:{lineno}: {label}")
    except (OSError, UnicodeDecodeError) as err:
        print(f"ERROR: cannot scan Lean proof files: {err}", file=sys.stderr)
        return 2
    for hit in hits:
        print(hit)
    if hits:
        return 1
    print(f"scanned {len(files)} Lean proof files: 0 forbidden constructs.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
