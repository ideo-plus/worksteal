"""YAML fenced block and Markdown relative link checks."""

from __future__ import annotations

import math
import os
import re
from collections.abc import Iterable
from pathlib import Path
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


def _yaml_struct_equal(left: object, right: object) -> bool:
    if type(left) is not type(right):
        return False
    if isinstance(left, dict):
        if left.keys() != right.keys():
            return False
        return all(_yaml_struct_equal(left[k], right[k]) for k in left)
    if isinstance(left, list):
        if len(left) != len(right):
            return False
        return all(_yaml_struct_equal(a, b) for a, b in zip(left, right))
    if isinstance(left, float) and math.isnan(left) and math.isnan(right):
        return True
    return left == right


def _validate_yaml_block(
    block_lines: list[str], rel: str, block_start: int, errors: list[str]
) -> tuple[object, bool]:
    yaml_text = "\n".join(block_lines)
    try:
        parsed = yaml.safe_load(yaml_text)
        if parsed is None:
            errors.append(f"{rel}:{block_start}: YAML code block parsed to empty/None")
            return None, False
        return parsed, True
    except yaml.YAMLError as exc:
        errors.append(f"{rel}:{block_start}: invalid YAML block: {exc}")
        return None, False


def _parse_yaml_blocks(
    md_path: Path, root: Path, errors: list[str]
) -> list[tuple[int, object, bool]] | None:
    rel = rel_str(md_path, root)
    if not md_path.is_file():
        errors.append(f"{rel}: required file does not exist")
        return None

    lines = md_path.read_text(encoding="utf-8").splitlines()
    fence = FenceTracker()
    is_yaml_fence = False
    block_start = 0
    block_lines: list[str] = []
    blocks: list[tuple[int, object, bool]] = []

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
                parsed, ok = _validate_yaml_block(block_lines, rel, block_start, errors)
                blocks.append((block_start, parsed, ok))
            is_yaml_fence = False
            block_lines = []
        elif event == "inside" and is_yaml_fence:
            block_lines.append(line)

    if fence.in_fence and is_yaml_fence:
        errors.append(f"{rel}:{block_start}: unclosed YAML fenced code block")

    if not blocks:
        errors.append(f"{rel}: no yaml fenced code blocks found")

    return blocks


def check_config_schema_yaml(
    config_schema_path: Path, root: Path, errors: list[str]
) -> int:
    en_blocks = _parse_yaml_blocks(config_schema_path, root, errors)
    ja_path = config_schema_path.with_name(f"{config_schema_path.stem}.ja.md")
    ja_blocks = _parse_yaml_blocks(ja_path, root, errors)

    if en_blocks is None or ja_blocks is None:
        return len(en_blocks) if en_blocks is not None else 0

    en_rel = rel_str(config_schema_path, root)
    ja_rel = rel_str(ja_path, root)

    if len(en_blocks) != len(ja_blocks):
        errors.append(
            f"{ja_rel}: YAML block count mismatch with {en_rel} "
            f"(en={len(en_blocks)}, ja={len(ja_blocks)})"
        )

    for idx, ((en_line, en_parsed, en_ok), (ja_line, ja_parsed, ja_ok)) in enumerate(
        zip(en_blocks, ja_blocks), start=1
    ):
        if en_ok and ja_ok and not _yaml_struct_equal(en_parsed, ja_parsed):
            errors.append(
                f"{ja_rel}:{ja_line}: YAML block #{idx} structure differs from "
                f"{en_rel}:{en_line}"
            )

    return len(en_blocks)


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
