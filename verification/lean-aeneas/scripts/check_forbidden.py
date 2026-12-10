"""手書き Lean 4 証明ファイルから、信頼を逃がす構文を検出する（ゼロゲート 4）。

コメント（`--` と入れ子の `/- ... -/`）と文字列リテラルの中身を空白に置き換えてから照合するため、
説明文中の語には反応せず、同じ行に doc コメントがある宣言も検出できる。照合は行単位ではなく
マスク後の全文に対して行い（複数行にまたがるコマンドも検出する）、一致位置から行番号を求める。

生文字列（`r"..."`、`r#"..."#` など `#` の数で閉じる形）も中身を空白にする。linter 抑制・`warningAsError false`・
`debug.skipKernelTC` はマスク前の全文にも照合し、補間文字列（`s!"{'"'}"` など）でマスクがずれても見逃さない。
引用識別子（`«…»`）は識別子として残し、中の `"` や `r#"` を文字列の開始と見なさない。オプション名の成分が `«…»` で
引用されていても検出する。`--self-test` は、生文字列の直後に
置いた linter 抑制などの正例を検出し、通常の文字列・コメント中の語を誤検知しないことを確かめる。

終了コード：0 = 該当なし、1 = 禁止構文あり、2 = 検査不能（パスがない・読めない・対象 0 件・自己検査の失敗）。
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
    # 属性リストのどの位置（`@[simp, implemented_by f]`）でも、`attribute [...]` コマンドでも検出する。
    (
        "implemented_by/extern attribute",
        re.compile(r"(?<![\w.'])(implemented_by|extern)(?![\w'])"),
    ),
    # 名前の成分は `«…»` で引用して書ける（`linter.«unusedVariables»` は `linter.unusedVariables` と同じ名前）。
    (
        "debug.skipKernelTC",
        re.compile(r"(?:debug|«debug»)\.(?:skipKernelTC|«skipKernelTC»)"),
    ),
    (
        "warningAsError false",
        re.compile(r"set_option\s+(?:warningAsError|«warningAsError»)\s+false\b"),
    ),
    (
        "linter suppression",
        re.compile(
            r"set_option\s+(?:linter|«linter»)(?:\.(?:[\w']+|«[^»]*»))+\s+false\b"
        ),
    ),
]

IDENT_CHAR = re.compile(r"[\w'.!?]")
RAW_STRING_START = re.compile(r'r(#*)"')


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
        elif c == "«":
            # 引用識別子は `»` まで識別子として残す（中の `"` や `r#"` を文字列の開始と見なさない）。
            end = text.find("»", i + 1)
            stop = n if end == -1 else end + 1
            out.append(text[i:stop])
            i = stop
        elif (
            c == "r"
            and not (i > 0 and IDENT_CHAR.match(text[i - 1]))
            and RAW_STRING_START.match(text, i)
        ):
            start = RAW_STRING_START.match(text, i)
            close = '"' + start.group(1)
            end = text.find(close, start.end())
            stop = n if end == -1 else end + len(close)
            out.extend("\n" if ch == "\n" else " " for ch in text[i:stop])
            i = stop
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


# 信頼を逃がす設定（linter 抑制・warningAsError の解除・カーネル検査の省略）は、マスク前の全文にも照合する。
# 補間文字列（`s!"{'"'}"` など）の中の `"` でマスクがずれても、後続の抑制を見逃さないためである。
# 証明ファイルでは、これらの語をコメントや文字列にも書かない。
UNMASKED_LABELS = {"debug.skipKernelTC", "warningAsError false", "linter suppression"}


def find_forbidden(text: str):
    """禁止構文の（行番号, 種類）を返す。"""
    masked = mask_comments_and_strings(text)
    found = set()
    for label, pattern in FORBIDDEN:
        sources = [masked, text] if label in UNMASKED_LABELS else [masked]
        for source in sources:
            for match in pattern.finditer(source):
                found.add((source.count("\n", 0, match.start()) + 1, label))
    return sorted(found)


SELF_TEST_POSITIVE = [
    'def s := r#"""#\nset_option linter.unusedVariables false',
    'def s := r"abc"\nset_option linter.unusedVariables false in\ntheorem t : True := trivial',
    'def s := r##"a"# still raw"##\ntheorem t : True := by sorry',
    'def s := "a\\"b"\naxiom bad : False',
    'def s := s!"{\'"\'}"\nset_option linter.unusedVariables false\ndef t := "x"',
    'def s := s!"{"\\""}"\nset_option linter.unusedVariables false\ndef t := "x"',
    "set_option linter.«unusedVariables» false",
    "set_option «linter».«unusedVariables» false in\ndef f (x : Nat) : Nat := 1",
    'def «r#""» := 0\nopaque hidden : Nat := 0',
    'def «a"b» := 0\naxiom bad : False',
]
SELF_TEST_NEGATIVE = [
    'def s := r#"sorry"#',
    'def s := r"sorry axiom"',
    'def s := r##"x"# axiom"##',
    'def s := "admit native_decide"',
    "-- sorry\n/- axiom -/ def tr := 1",
    "def br := 2\ndef c := 'r'",
    "def «weird name» := 0",
]


def self_test() -> int:
    failures = []
    for case in SELF_TEST_POSITIVE:
        if not find_forbidden(case):
            failures.append(f"missed: {case!r}")
    for case in SELF_TEST_NEGATIVE:
        if find_forbidden(case):
            failures.append(f"false positive: {case!r}")
    for failure in failures:
        print(f"ERROR: self-test {failure}", file=sys.stderr)
    if failures:
        return 2
    print(
        f"self-test: {len(SELF_TEST_POSITIVE)} positive and {len(SELF_TEST_NEGATIVE)} negative cases passed."
    )
    return 0


def main(argv) -> int:
    if argv == ["--self-test"]:
        return self_test()
    try:
        files = lean_files(argv)
        if not files:
            print("ERROR: no Lean proof files to scan.", file=sys.stderr)
            return 2
        hits = []
        for path in files:
            for lineno, label in find_forbidden(path.read_text(encoding="utf-8")):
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
