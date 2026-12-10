"""YAML fenced block and Markdown relative link checks."""

from __future__ import annotations

import os
import re
from pathlib import Path
from typing import Iterable
from urllib.parse import unquote

import yaml

from docs_consistency.common import FenceTracker, rel_str

SKIP_DIRS = {
    ".git",
    "target",
    "node_modules",
    ".venv",
    "__pycache__",
    ".lake",
    ".aeneas",
}

MD_INLINE_LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)]+)\)")
MD_REF_DEF_RE = re.compile(r"^\s{0,3}\[([^\]]+)\]:\s*(.+)$")
MD_REF_LINK_RE = re.compile(r"!?\[([^\]]+)\]\[([^\]]*)\]")
INLINE_CODE_RE = re.compile(r"`[^`]*`")
EXTERNAL_SCHEME_RE = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")


def _validate_yaml_block(
    block_lines: list[str], rel: str, block_start: int, errors: list[str]
) -> None:
    yaml_text = "\n".join(block_lines)
    try:
        parsed = yaml.safe_load(yaml_text)
        if parsed is None:
            errors.append(f"{rel}:{block_start}: YAML code block parsed to empty/None")
    except yaml.YAMLError as exc:
        errors.append(f"{rel}:{block_start}: invalid YAML block: {exc}")


def check_config_schema_yaml(
    config_schema_path: Path, root: Path, errors: list[str]
) -> int:
    rel = rel_str(config_schema_path, root)
    if not config_schema_path.is_file():
        errors.append(f"{rel}: required file does not exist")
        return 0

    lines = config_schema_path.read_text(encoding="utf-8").splitlines()
    fence = FenceTracker()
    is_yaml_fence = False
    block_start = 0
    block_lines: list[str] = []
    yaml_count = 0

    for lineno, line in enumerate(lines, start=1):
        event = fence.step(line.strip())
        if event == "open":
            info = fence.info.strip()
            lang = info.split(None, 1)[0].lower() if info else ""
            is_yaml_fence = lang in ("yaml", "yml")
            block_start = lineno
            block_lines = []
        elif event == "close":
            if is_yaml_fence:
                yaml_count += 1
                _validate_yaml_block(block_lines, rel, block_start, errors)
            is_yaml_fence = False
            block_lines = []
        elif event == "inside" and is_yaml_fence:
            block_lines.append(line)

    if fence.in_fence and is_yaml_fence:
        errors.append(f"{rel}:{block_start}: unclosed YAML fenced code block")

    if yaml_count == 0:
        errors.append(f"{rel}: no yaml fenced code blocks found")

    return yaml_count


def iter_markdown_files(root: Path) -> Iterable[Path]:
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS)
        for fname in sorted(filenames):
            if fname.endswith(".md"):
                yield Path(dirpath) / fname


def extract_link_target(raw_target: str) -> str:
    target = raw_target.strip()
    if target.startswith("<") and ">" in target:
        return target[1 : target.index(">")].strip()
    parts = target.split(None, 1)
    return parts[0] if parts else ""


def validate_relative_target(
    target: str,
    md_path: Path,
    rel: str,
    lineno: int,
    root_resolved: Path,
    errors: list[str],
) -> bool:
    if not target or target.startswith("#") or EXTERNAL_SCHEME_RE.match(target):
        return False

    path_part = unquote(target.split("#", 1)[0].split("?", 1)[0])
    if not path_part:
        return False

    if path_part.startswith("/"):
        resolved = (root_resolved / path_part.lstrip("/")).resolve()
    else:
        resolved = (md_path.parent / path_part).resolve()

    try:
        resolved.relative_to(root_resolved)
    except ValueError:
        errors.append(
            f"{rel}:{lineno}: relative link escapes repository root: '{target}'"
        )
        return True

    if not resolved.exists():
        errors.append(f"{rel}:{lineno}: broken relative link '{target}'")
    return True


def _collect_markdown_content(
    lines: list[str],
) -> tuple[list[tuple[int, str]], dict[str, tuple[int, str]]]:
    non_fence_lines: list[tuple[int, str]] = []
    ref_defs: dict[str, tuple[int, str]] = {}
    fence = FenceTracker()

    for lineno, line in enumerate(lines, start=1):
        if fence.step(line.strip()) != "outside":
            continue
        ref_m = MD_REF_DEF_RE.match(line)
        if ref_m:
            label = ref_m.group(1).strip().lower()
            target = extract_link_target(ref_m.group(2))
            ref_defs.setdefault(label, (lineno, target))
        else:
            non_fence_lines.append((lineno, line))

    return non_fence_lines, ref_defs


def _check_single_markdown_file(
    md_path: Path, root: Path, root_resolved: Path, errors: list[str]
) -> int:
    rel = rel_str(md_path, root)
    lines = md_path.read_text(encoding="utf-8").splitlines()
    non_fence_lines, ref_defs = _collect_markdown_content(lines)

    checked_links = 0
    checked_ref_labels: set[str] = set()

    for lineno, line in non_fence_lines:
        scrubbed = INLINE_CODE_RE.sub("", line)
        for match in MD_INLINE_LINK_RE.finditer(scrubbed):
            target = extract_link_target(match.group(1))
            if validate_relative_target(
                target, md_path, rel, lineno, root_resolved, errors
            ):
                checked_links += 1

        for match in MD_REF_LINK_RE.finditer(scrubbed):
            label = (match.group(2) or match.group(1)).strip().lower()
            if label not in ref_defs:
                continue
            _, target = ref_defs[label]
            checked_ref_labels.add(label)
            if validate_relative_target(
                target, md_path, rel, lineno, root_resolved, errors
            ):
                checked_links += 1

    for label, (def_lineno, target) in ref_defs.items():
        if label in checked_ref_labels:
            continue
        if validate_relative_target(
            target, md_path, rel, def_lineno, root_resolved, errors
        ):
            checked_links += 1

    return checked_links


def check_markdown_links(root: Path, errors: list[str]) -> int:
    checked_links = 0
    root_resolved = root.resolve()

    for md_path in iter_markdown_files(root):
        checked_links += _check_single_markdown_file(
            md_path, root, root_resolved, errors
        )

    return checked_links
