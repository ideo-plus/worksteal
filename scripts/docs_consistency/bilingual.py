"""Bilingual documentation pair and language-switcher checks."""

from __future__ import annotations

from pathlib import Path

from docs_consistency.common import rel_str
from docs_consistency.markdown import iter_markdown_files

JA_SUFFIX = ".ja.md"
HEADER_SCAN_LINES = 10


def expected_en_switcher(stem: str) -> str:
    return f"> Language: **English** | [日本語]({stem}.ja.md)"


def expected_ja_switcher(stem: str) -> str:
    return f"> 言語: [English]({stem}.md) | **日本語**"


def _has_header_line(path: Path, expected: str) -> bool:
    lines = path.read_text(encoding="utf-8").splitlines()
    return any(line.strip() == expected for line in lines[:HEADER_SCAN_LINES])


def check_bilingual_docs(root: Path, errors: list[str]) -> int:
    """Validate every existing `*.ja.md` file against its English primary `*.md`.

    Checks:
    1. Every `<dir>/<stem>.ja.md` has a matching `<dir>/<stem>.md` (no orphan `.ja.md`).
    2. Both files include the unified bidirectional language switcher within the
       first 10 lines.
    """
    checked_pairs = 0

    for ja_path in iter_markdown_files(root):
        if not ja_path.name.endswith(JA_SUFFIX):
            continue

        ja_rel = rel_str(ja_path, root)
        stem = ja_path.name[: -len(JA_SUFFIX)]
        if not stem:
            errors.append(f"{ja_rel}: invalid Japanese translation filename")
            continue

        en_path = ja_path.with_name(f"{stem}.md")
        en_rel = rel_str(en_path, root)
        if not en_path.is_file():
            errors.append(
                f"{ja_rel}: orphan Japanese translation "
                f"(missing English primary '{en_rel}')"
            )
            continue

        checked_pairs += 1

        en_switcher = expected_en_switcher(stem)
        if not _has_header_line(en_path, en_switcher):
            errors.append(
                f"{en_rel}: missing language switcher within first "
                f"{HEADER_SCAN_LINES} lines (expected '{en_switcher}')"
            )

        ja_switcher = expected_ja_switcher(stem)
        if not _has_header_line(ja_path, ja_switcher):
            errors.append(
                f"{ja_rel}: missing language switcher within first "
                f"{HEADER_SCAN_LINES} lines (expected '{ja_switcher}')"
            )

    return checked_pairs


__all__ = [
    "HEADER_SCAN_LINES",
    "JA_SUFFIX",
    "check_bilingual_docs",
    "expected_en_switcher",
    "expected_ja_switcher",
]
