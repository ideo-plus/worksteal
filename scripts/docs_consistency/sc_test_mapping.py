"""Machine traceability between Gherkin @SC-NNN scenarios and Quint / Rust tests.

Rules (design §4.8):
1. Every @SC-NNN in features/*.feature has at least one Quint `run scNNN…Test` or
   Rust test function named `sc_NNN_…`.
2. Every SC number named by a test exists in features/ (catches typos).
3. Every SC listed as outside the Quint model in verification/quint/README.md
   (the bullets under the "Outside the Quint model:" marker) has a Rust test,
   and verification/quint/README.ja.md (under "Quint モデル外：") lists the exact
   same set of external SCs. The lists are read from the READMEs, never written
   into this script.

Quint test names may cover several scenarios: `sc008And009…Test` covers 008 and 009,
`sc012To014…Test` covers 012 through 014.

Rust test functions are the `fn` right after `#[test]` (other attributes may sit in
between) and every `fn` inside a `proptest!` block. Comments and literals are masked before matching declarations.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Literal

from docs_consistency.common import FenceTracker, rel_str

ReadmeLang = Literal["en", "ja"]

QUINT_RUN_RE = re.compile(
    r"^\s*run\s+sc(\d{3})((?:(?:And|To)\d{3})*)[A-Za-z0-9]*Test\b"
)
QUINT_LINK_RE = re.compile(r"(And|To)(\d{3})")
RUST_FN_RE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?fn\s+(sc_(\d{3})_[a-z0-9_]+)\s*[<(]"
)
ANY_FN_RE = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?fn\s+\w+")
TEST_ATTR_RE = re.compile(r"^\s*#\[test\]")
OTHER_ATTR_RE = re.compile(r"^\s*#\[")
PROPTEST_RE = re.compile(r"^\s*(?:proptest::)?proptest!\s*[\({]")
MODEL_EXTERNAL_SPECS: dict[ReadmeLang, tuple[str, str, str, str]] = {
    # lang -> (expected_marker, other_marker_stem, expected_colon, wrong_colon)
    "en": ("Outside the Quint model:", "Quint モデル外", ":", "："),
    "ja": ("Quint モデル外：", "Outside the Quint model", "：", ":"),
}
ANY_EXTERNAL_MARKER_RE = re.compile(
    r"(?:outside\s+the\s+quint\s+model|Quint\s*モデル外)",
    re.IGNORECASE,
)
NESTED_BULLET_RE = re.compile(r"^\s*[-*+]\s+")
SC_REF_RE = re.compile(r"SC-(\d{3})")


@dataclass
class TestMapping:
    """Where each SC number is exercised: `{sc_num: [location, ...]}`."""

    quint: dict[int, list[str]] = field(default_factory=dict)
    rust: dict[int, list[str]] = field(default_factory=dict)


def quint_numbers(first: str, links: str) -> list[int]:
    numbers = [int(first)]
    for kind, num in QUINT_LINK_RE.findall(links):
        last = numbers[-1]
        target = int(num)
        if kind == "To" and target > last:
            numbers.extend(range(last + 1, target + 1))
        else:
            numbers.append(target)
    return numbers


# Consume a whole literal so comment delimiters or declarations in its body never
# become tokens. A Rust lifetime does not match the single-character literal.
RUST_LEXEME = re.compile(
    r'//[^\n]*|/\*|(?:br|cr|r)(?P<hash>\#{0,255})"|"(?:\\.|[^"\\])*"|'
    r"'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'",
    re.DOTALL,
)
BLOCK_DELIMITER = re.compile(r"/\*|\*/")


def rust_code_lines(source: str):
    """Mask comments and literals, preserving line numbers and token boundaries."""
    chunks = []
    pos = 0
    while token := RUST_LEXEME.search(source, pos):
        chunks.append(source[pos : token.start()])
        end = token.end()
        if token.group() == "/*":
            depth = 1
            for delimiter in BLOCK_DELIMITER.finditer(source, end):
                depth += 1 if delimiter.group() == "/*" else -1
                if depth == 0:
                    end = delimiter.end()
                    break
            else:
                end = len(source)
        elif token.group("hash") is not None:
            closer = '"' + token.group("hash")
            closing = source.find(closer, end)
            end = len(source) if closing < 0 else closing + len(closer)
        chunks.append(re.sub(r"[^\n]+", " ", source[token.start() : end]))
        pos = end
    chunks.append(source[pos:])
    return "".join(chunks).splitlines()


# Quint 0.35.0 strings end at the next double quote, including after a backslash.
# Its block comments end at the first closing delimiter.
QUINT_NON_CODE = re.compile(r'//[^\n]*|/\*.*?(?:\*/|\Z)|"[^"]*(?:"|\Z)', re.DOTALL)


def quint_code_lines(source: str):
    return QUINT_NON_CODE.sub(
        lambda m: re.sub(r"[^\n]+", " ", m.group()), source
    ).splitlines()


def collect_quint(quint_dir: Path, root: Path, mapping: TestMapping) -> None:
    for path in sorted(quint_dir.rglob("*.qnt")):
        rel = rel_str(path, root)
        for lineno, line in enumerate(
            quint_code_lines(path.read_text(encoding="utf-8")), 1
        ):
            match = QUINT_RUN_RE.match(line)
            if not match:
                continue
            for num in quint_numbers(match.group(1), match.group(2)):
                mapping.quint.setdefault(num, []).append(f"{rel}:{lineno}")


def rust_test_functions(text: str) -> list[tuple[int, str, int]]:
    """Return `(lineno, name, sc_num)` for SC-named Rust test functions."""
    found: list[tuple[int, str, int]] = []
    pending_test = False
    proptest_depth = 0
    for lineno, line in enumerate(rust_code_lines(text), 1):
        stripped = line.strip()
        if proptest_depth == 0 and PROPTEST_RE.match(line):
            proptest_depth = max(
                line.count("{") + line.count("(") - line.count("}") - line.count(")"), 1
            )
            continue
        in_proptest = proptest_depth > 0
        if in_proptest:
            proptest_depth += (
                line.count("{") + line.count("(") - line.count("}") - line.count(")")
            )
            proptest_depth = max(proptest_depth, 0)
        if TEST_ATTR_RE.match(line):
            pending_test = True
            continue
        match = RUST_FN_RE.match(line)
        if match and (pending_test or in_proptest):
            found.append((lineno, match.group(1), int(match.group(2))))
        if ANY_FN_RE.match(line) or (stripped and not OTHER_ATTR_RE.match(line)):
            pending_test = False
    return found


def collect_rust(crates_dir: Path, root: Path, mapping: TestMapping) -> None:
    for path in sorted(crates_dir.rglob("*.rs")):
        parts = path.relative_to(crates_dir).parts
        if "target" in parts or not ("src" in parts or "tests" in parts):
            continue
        rel = rel_str(path, root)
        for lineno, name, num in rust_test_functions(path.read_text(encoding="utf-8")):
            mapping.rust.setdefault(num, []).append(f"{rel}:{lineno}: {name}")


def model_external_scs(
    readme: Path,
    root: Path,
    errors: list[str],
    *,
    lang: ReadmeLang = "en",
) -> set[int]:
    """SC numbers in nested bullets under the language-specific external-SC marker."""
    if lang not in MODEL_EXTERNAL_SPECS:
        raise ValueError(f"Unsupported Quint README language: {lang!r}")
    expected_marker, other_stem, expected_colon, wrong_colon = MODEL_EXTERNAL_SPECS[
        lang
    ]
    rel = rel_str(readme, root)
    if not readme.is_file():
        errors.append(f"{rel}: Quint README is missing")
        return set()

    lines = readme.read_text(encoding="utf-8").splitlines()
    fence = FenceTracker()
    found: set[int] = set()
    index = 0

    while index < len(lines):
        line = lines[index]
        lineno = index + 1
        if fence.step(line.strip()) != "outside":
            index += 1
            continue

        if line.lstrip().startswith("-") and ANY_EXTERNAL_MARKER_RE.search(line):
            has_expected = expected_marker in line
            has_other = other_stem.lower() in line.lower()
            if not has_expected or has_other:
                errors.append(
                    f"{rel}:{lineno}: malformed external-SC marker for lang={lang} "
                    f"(expected '{expected_marker}')"
                )
                index += 1
                continue

            indent = len(line) - len(line.lstrip())
            index += 1
            while index < len(lines):
                nested = lines[index]
                nested_lineno = index + 1
                nested_indent = len(nested) - len(nested.lstrip())
                if not nested.strip() or nested_indent <= indent:
                    break
                if fence.step(nested.strip()) != "outside":
                    index += 1
                    continue
                if not NESTED_BULLET_RE.match(nested):
                    index += 1
                    continue

                if expected_colon not in nested:
                    errors.append(
                        f"{rel}:{nested_lineno}: malformed external-SC bullet for "
                        f"lang={lang} (expected '{expected_colon}' separator)"
                    )
                    index += 1
                    continue

                head = nested.split(expected_colon, 1)[0]
                if wrong_colon in head:
                    errors.append(
                        f"{rel}:{nested_lineno}: malformed external-SC bullet for "
                        f"lang={lang} (unexpected '{wrong_colon}' before '{expected_colon}')"
                    )
                    index += 1
                    continue

                found.update(int(num) for num in SC_REF_RE.findall(head))
                index += 1
            continue

        index += 1

    if not found:
        errors.append(f"{rel}: no SC listed under the '{expected_marker}' bullet")
    return found


def check_sc_test_mapping(
    root: Path, sc_nums: set[int], errors: list[str]
) -> TestMapping:
    mapping = TestMapping()
    collect_quint(root / "verification" / "quint", root, mapping)
    collect_rust(root / "crates", root, mapping)
    en_readme = root / "verification" / "quint" / "README.md"
    ja_readme = root / "verification" / "quint" / "README.ja.md"
    external = model_external_scs(en_readme, root, errors, lang="en")
    ja_external = model_external_scs(ja_readme, root, errors, lang="ja")
    if en_readme.is_file() and ja_readme.is_file() and external != ja_external:
        only_en = sorted(external - ja_external)
        only_ja = sorted(ja_external - external)
        parts: list[str] = []
        if only_en:
            parts.append("only in EN: " + ", ".join(f"SC-{n:03d}" for n in only_en))
        if only_ja:
            parts.append("only in JA: " + ", ".join(f"SC-{n:03d}" for n in only_ja))
        errors.append(
            f"{rel_str(ja_readme, root)}: external SC set mismatch with "
            f"{rel_str(en_readme, root)} ({'; '.join(parts)})"
        )

    for num in sorted(sc_nums):
        if num not in mapping.quint and num not in mapping.rust:
            errors.append(
                f"SC-{num:03d}: no Quint `run sc{num:03d}…Test` and no Rust test `sc_{num:03d}_…`"
            )
    for kind, table in (("Quint", mapping.quint), ("Rust", mapping.rust)):
        for num in sorted(set(table) - sc_nums):
            for location in table[num]:
                errors.append(
                    f"{location}: {kind} test names SC-{num:03d}, which is not defined in features/"
                )
    for num in sorted(external):
        if num not in sc_nums:
            errors.append(
                f"SC-{num:03d}: listed outside the Quint model but not defined in features/"
            )
        elif num not in mapping.rust:
            errors.append(
                f"SC-{num:03d}: outside the Quint model (verification/quint/README.md) "
                f"but has no Rust test `sc_{num:03d}_…`"
            )
    return mapping


__all__ = [
    "TestMapping",
    "check_sc_test_mapping",
    "quint_numbers",
    "rust_test_functions",
]
