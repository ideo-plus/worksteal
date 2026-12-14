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
    """Validate that every Markdown document in the repository forms a valid EN/JA pair.

    Checks:
    1. Every English primary `<dir>/<stem>.md` has a matching `<dir>/<stem>.ja.md`.
    2. Every `<dir>/<stem>.ja.md` has a matching `<dir>/<stem>.md` (no orphan `.ja.md`).
    3. Both files include the unified bidirectional language switcher within the
       first 10 lines.
    """
    en_paths: list[Path] = []
    ja_paths: list[Path] = []

    for md_path in iter_markdown_files(root):
        if md_path.name.endswith(JA_SUFFIX):
            ja_paths.append(md_path)
        else:
            en_paths.append(md_path)

    checked_pairs = 0
    seen_en: set[Path] = set()

    for en_path in en_paths:
        en_rel = rel_str(en_path, root)
        stem = en_path.name[: -len(".md")]
        if not stem:
            errors.append(f"{en_rel}: invalid Markdown filename")
            continue

        seen_en.add(en_path)
        ja_path = en_path.with_name(f"{stem}{JA_SUFFIX}")
        ja_rel = rel_str(ja_path, root)
        if not ja_path.is_file():
            errors.append(
                f"{en_rel}: missing Japanese translation (expected '{ja_rel}')"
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

    for ja_path in ja_paths:
        ja_rel = rel_str(ja_path, root)
        stem = ja_path.name[: -len(JA_SUFFIX)]
        if not stem:
            errors.append(f"{ja_rel}: invalid Japanese translation filename")
            continue

        en_path = ja_path.with_name(f"{stem}.md")
        if en_path not in seen_en and not en_path.is_file():
            en_rel = rel_str(en_path, root)
            errors.append(
                f"{ja_rel}: orphan Japanese translation "
                f"(missing English primary '{en_rel}')"
            )

    return checked_pairs


__all__ = [
    "HEADER_SCAN_LINES",
    "JA_SUFFIX",
    "check_bilingual_docs",
    "expected_en_switcher",
    "expected_ja_switcher",
]
