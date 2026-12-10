#!/usr/bin/env python3
"""Deterministic documentation and specification consistency checker for worksteal.

Checks:
1. Bidirectional consistency and contiguous numbering between REQ-WS-* definitions
   in docs/spec/srs.md and @REQ-WS-* / @SC-* tags in features/*.feature.
2. Gherkin syntax, indentation, keyword structure, Examples/data table column counts,
   and absence of forbidden internal implementation terms in features/*.feature.
3. Valid YAML syntax (via yaml.safe_load) for all ```yaml fenced blocks in
   docs/design/config-schema.md.
4. No broken relative links across all Markdown files in the repository.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from pathlib import Path
from typing import Iterable
from urllib.parse import unquote

import yaml

REQ_HEADER_RE = re.compile(r"^####\s+(REQ-WS-(\d+))\b")
SRS_SC_LINE_RE = re.compile(r"^\s*-\s+\*\*受け入れシナリオ\*\*\s*[：:]\s*(.+)$")
SC_ID_RE = re.compile(r"\b(SC-(\d+))\b")
TAG_RE = re.compile(r"@([A-Za-z0-9_-]+)")
REQ_TAG_RE = re.compile(r"^REQ-WS-(\d+)$")
SC_TAG_RE = re.compile(r"^SC-(\d+)$")
PLACEHOLDER_RE = re.compile(r"<([^<>\s]+)>")

FORBIDDEN_GHERKIN_TERMS = (
    "Functional Core",
    "Imperative Shell",
    "DomainEffect",
)
FORBIDDEN_GHERKIN_RE = re.compile(
    "|".join(rf"\b{re.escape(term)}\b" for term in FORBIDDEN_GHERKIN_TERMS),
    re.IGNORECASE,
)

STEP_KEYWORDS = ("Given ", "When ", "Then ", "And ", "But ", "* ")
SKIP_DIRS = {".git", "target", "node_modules", ".venv", "__pycache__"}

MD_LINK_RE = re.compile(r"!?\[[^\]]*\]\(([^)]+)\)")
INLINE_CODE_RE = re.compile(r"`[^`]*`")
EXTERNAL_SCHEME_RE = re.compile(r"^[a-zA-Z][a-zA-Z0-9+.-]*:")


def rel_str(path: Path, root: Path) -> str:
    try:
        return path.relative_to(root).as_posix()
    except ValueError:
        return path.as_posix()


def check_contiguous(prefix: str, nums: set[int], location: str, errors: list[str]) -> None:
    if not nums:
        errors.append(f"{location}: no {prefix}-* IDs found")
        return
    max_num = max(nums)
    expected = set(range(1, max_num + 1))
    missing = sorted(expected - nums)
    if missing:
        missing_fmt = ", ".join(f"{prefix}-{n:03d}" for n in missing)
        errors.append(f"{location}: non-contiguous {prefix}-* IDs; missing: {missing_fmt}")


def parse_srs(srs_path: Path, root: Path, errors: list[str]) -> tuple[dict[str, set[str]], set[int]]:
    req_to_scs: dict[str, set[str]] = {}
    req_nums: set[int] = set()
    rel = rel_str(srs_path, root)

    if not srs_path.is_file():
        errors.append(f"{rel}: required file does not exist")
        return req_to_scs, req_nums

    lines = srs_path.read_text(encoding="utf-8").splitlines()
    current_req: str | None = None
    current_req_line = 0
    found_sc_line = False

    def finalize_current() -> None:
        if current_req is not None and not found_sc_line:
            errors.append(
                f"{rel}:{current_req_line}: {current_req} is missing '受け入れシナリオ' line"
            )

    for lineno, line in enumerate(lines, start=1):
        header_match = REQ_HEADER_RE.match(line)
        if header_match:
            finalize_current()
            req_id = header_match.group(1)
            req_num = int(header_match.group(2))
            if req_id in req_to_scs:
                errors.append(f"{rel}:{lineno}: duplicate requirement definition {req_id}")
            else:
                req_to_scs[req_id] = set()
                req_nums.add(req_num)
            current_req = req_id
            current_req_line = lineno
            found_sc_line = False
            continue

        if current_req is not None and line.startswith("##"):
            finalize_current()
            current_req = None
            found_sc_line = False
            continue

        if current_req is not None:
            sc_line_match = SRS_SC_LINE_RE.match(line)
            if sc_line_match:
                found_sc_line = True
                scs = [m.group(1) for m in SC_ID_RE.finditer(sc_line_match.group(1))]
                if not scs:
                    errors.append(
                        f"{rel}:{lineno}: {current_req} has '受け入れシナリオ' line with no SC-* IDs"
                    )
                req_to_scs[current_req].update(scs)

    finalize_current()
    check_contiguous("REQ-WS", req_nums, rel, errors)
    return req_to_scs, req_nums


def split_table_row(stripped: str) -> list[str] | None:
    if not (stripped.startswith("|") and stripped.endswith("|") and len(stripped) >= 2):
        return None
    cells = [cell.strip() for cell in stripped[1:-1].split("|")]
    return cells


def parse_and_check_features(
    features_dir: Path, root: Path, errors: list[str]
) -> tuple[dict[str, set[str]], set[str], set[int]]:
    req_to_scs: dict[str, set[str]] = {}
    all_scs: set[str] = set()
    sc_nums: set[int] = set()
    sc_locations: dict[str, str] = {}

    if not features_dir.is_dir():
        errors.append(f"{rel_str(features_dir, root)}: features directory does not exist")
        return req_to_scs, all_scs, sc_nums

    feature_files = sorted(features_dir.glob("*.feature"))
    if not feature_files:
        errors.append(f"{rel_str(features_dir, root)}: no .feature files found")
        return req_to_scs, all_scs, sc_nums

    for fpath in feature_files:
        rel = rel_str(fpath, root)
        lines = fpath.read_text(encoding="utf-8").splitlines()

        feature_indent: int | None = None
        rule_indent: int | None = None
        scenario_indent: int | None = None
        in_block: str | None = None  # "feature_desc", "rule_desc", "background", "scenario", "outline", "examples"
        block_has_step = False
        pending_tags: list[tuple[int, int, str]] = []  # (lineno, indent, tag)

        outline_placeholders: set[str] = set()
        outline_has_examples = False
        outline_start_line = 0
        examples_indent: int | None = None
        examples_header: list[str] | None = None
        examples_rows = 0
        examples_start_line = 0

        active_table_cols: int | None = None
        active_table_indent: int | None = None

        def close_examples() -> None:
            nonlocal examples_header, examples_rows, examples_indent
            if in_block == "examples":
                if examples_header is None:
                    errors.append(f"{rel}:{examples_start_line}: Examples block is missing a table header")
                elif examples_rows == 0:
                    errors.append(f"{rel}:{examples_start_line}: Examples block has no data rows")
                else:
                    missing_ph = sorted(outline_placeholders - set(examples_header))
                    if missing_ph:
                        errors.append(
                            f"{rel}:{examples_start_line}: Examples table missing placeholder column(s): "
                            + ", ".join(missing_ph)
                        )
            examples_header = None
            examples_rows = 0
            examples_indent = None

        def close_outline() -> None:
            nonlocal outline_placeholders, outline_has_examples
            close_examples()
            if in_block in ("outline", "examples") and not outline_has_examples:
                errors.append(f"{rel}:{outline_start_line}: Scenario Outline is missing an Examples section")
            outline_placeholders = set()
            outline_has_examples = False

        for lineno, raw_line in enumerate(lines, start=1):
            if "\t" in raw_line:
                errors.append(f"{rel}:{lineno}: tab character in indentation is not allowed")

            forbidden_match = FORBIDDEN_GHERKIN_RE.search(raw_line)
            if forbidden_match:
                errors.append(
                    f"{rel}:{lineno}: forbidden internal implementation term '{forbidden_match.group(0)}'"
                )

            stripped = raw_line.strip()
            if not stripped or stripped.startswith("#"):
                active_table_cols = None
                active_table_indent = None
                continue

            indent = len(raw_line) - len(raw_line.lstrip(" "))

            # Tag line
            if stripped.startswith("@"):
                active_table_cols = None
                active_table_indent = None
                tokens = stripped.split()
                for tok in tokens:
                    m = TAG_RE.fullmatch(tok)
                    if not m:
                        errors.append(f"{rel}:{lineno}: invalid tag syntax '{tok}'")
                    else:
                        pending_tags.append((lineno, indent, m.group(1)))
                continue

            # Table row
            if stripped.startswith("|"):
                cells = split_table_row(stripped)
                if cells is None or len(cells) == 0:
                    errors.append(f"{rel}:{lineno}: malformed Gherkin table row")
                    continue
                if in_block == "examples":
                    if examples_indent is not None and indent <= examples_indent:
                        errors.append(
                            f"{rel}:{lineno}: Examples table row must be indented deeper than Examples"
                        )
                    if examples_header is None:
                        examples_header = cells
                        active_table_cols = len(cells)
                        active_table_indent = indent
                    else:
                        if len(cells) != len(examples_header):
                            errors.append(
                                f"{rel}:{lineno}: Examples row has {len(cells)} columns, expected {len(examples_header)}"
                            )
                        if active_table_indent is not None and indent != active_table_indent:
                            errors.append(
                                f"{rel}:{lineno}: inconsistent Examples table indentation ({indent} vs {active_table_indent})"
                            )
                        examples_rows += 1
                elif in_block in ("background", "scenario", "outline") and block_has_step:
                    if active_table_cols is None:
                        active_table_cols = len(cells)
                        active_table_indent = indent
                    else:
                        if len(cells) != active_table_cols:
                            errors.append(
                                f"{rel}:{lineno}: data table row has {len(cells)} columns, expected {active_table_cols}"
                            )
                        if active_table_indent is not None and indent != active_table_indent:
                            errors.append(
                                f"{rel}:{lineno}: inconsistent data table indentation ({indent} vs {active_table_indent})"
                            )
                else:
                    errors.append(f"{rel}:{lineno}: table row outside of step or Examples block")
                continue

            active_table_cols = None
            active_table_indent = None

            # Feature:
            if stripped.startswith("Feature:"):
                if feature_indent is not None:
                    errors.append(f"{rel}:{lineno}: multiple Feature declarations in one file")
                if indent != 0:
                    errors.append(f"{rel}:{lineno}: Feature must be at column 0 (found indent {indent})")
                for tline, tindent, _ in pending_tags:
                    if tindent != indent:
                        errors.append(f"{rel}:{tline}: tag indent ({tindent}) does not match Feature ({indent})")
                pending_tags = []
                feature_indent = indent
                in_block = "feature_desc"
                continue

            if feature_indent is None:
                errors.append(f"{rel}:{lineno}: content before Feature declaration")
                continue

            # Rule:
            if stripped.startswith("Rule:"):
                close_outline()
                if indent <= feature_indent:
                    errors.append(f"{rel}:{lineno}: Rule must be indented deeper than Feature")
                for tline, tindent, _ in pending_tags:
                    if tindent != indent:
                        errors.append(f"{rel}:{tline}: tag indent ({tindent}) does not match Rule ({indent})")
                pending_tags = []
                rule_indent = indent
                scenario_indent = None
                in_block = "rule_desc"
                block_has_step = False
                continue

            # Background:
            if stripped.startswith("Background:"):
                close_outline()
                parent_indent = rule_indent if rule_indent is not None else feature_indent
                if indent <= parent_indent:
                    errors.append(f"{rel}:{lineno}: Background must be indented deeper than parent block")
                if pending_tags:
                    errors.append(f"{rel}:{lineno}: Background cannot have tags")
                    pending_tags = []
                scenario_indent = indent
                in_block = "background"
                block_has_step = False
                continue

            # Scenario: / Scenario Outline:
            if stripped.startswith("Scenario:") or stripped.startswith("Scenario Outline:"):
                close_outline()
                is_outline = stripped.startswith("Scenario Outline:")
                parent_indent = rule_indent if rule_indent is not None else feature_indent
                if indent <= parent_indent:
                    errors.append(
                        f"{rel}:{lineno}: Scenario must be indented deeper than enclosing Feature/Rule"
                    )
                for tline, tindent, _ in pending_tags:
                    if tindent != indent:
                        errors.append(
                            f"{rel}:{tline}: tag indent ({tindent}) does not match Scenario ({indent})"
                        )

                sc_tags: list[str] = []
                req_tags: list[str] = []
                for _, _, tag in pending_tags:
                    sc_m = SC_TAG_RE.match(tag)
                    req_m = REQ_TAG_RE.match(tag)
                    if sc_m:
                        sc_tags.append(tag)
                    elif req_m:
                        req_tags.append(tag)

                if len(sc_tags) != 1:
                    errors.append(
                        f"{rel}:{lineno}: Scenario must have exactly 1 @SC-* tag (found {len(sc_tags)})"
                    )
                else:
                    sc_id = sc_tags[0]
                    sc_num = int(SC_TAG_RE.match(sc_id).group(1))  # type: ignore[union-attr]
                    if sc_id in sc_locations:
                        errors.append(
                            f"{rel}:{lineno}: duplicate @{sc_id} (previously defined at {sc_locations[sc_id]})"
                        )
                    else:
                        sc_locations[sc_id] = f"{rel}:{lineno}"
                        all_scs.add(sc_id)
                        sc_nums.add(sc_num)

                    if not req_tags:
                        errors.append(f"{rel}:{lineno}: Scenario @{sc_id} must have at least 1 @REQ-WS-* tag")
                    seen_req: set[str] = set()
                    for req_id in req_tags:
                        if req_id in seen_req:
                            errors.append(f"{rel}:{lineno}: duplicate @{req_id} on Scenario @{sc_id}")
                        seen_req.add(req_id)
                        req_to_scs.setdefault(req_id, set()).add(sc_id)

                pending_tags = []
                scenario_indent = indent
                in_block = "outline" if is_outline else "scenario"
                block_has_step = False
                if is_outline:
                    outline_start_line = lineno
                    outline_placeholders = set()
                    outline_has_examples = False
                continue

            # Examples:
            if stripped.startswith("Examples:"):
                if in_block not in ("outline", "examples"):
                    errors.append(f"{rel}:{lineno}: Examples outside of Scenario Outline")
                    pending_tags = []
                    continue
                if in_block == "examples":
                    close_examples()
                if scenario_indent is not None and indent <= scenario_indent:
                    errors.append(f"{rel}:{lineno}: Examples must be indented deeper than Scenario Outline")
                for tline, tindent, _ in pending_tags:
                    if tindent != indent:
                        errors.append(
                            f"{rel}:{tline}: tag indent ({tindent}) does not match Examples ({indent})"
                        )
                pending_tags = []
                in_block = "examples"
                outline_has_examples = True
                examples_indent = indent
                examples_header = None
                examples_rows = 0
                examples_start_line = lineno
                continue

            if pending_tags:
                errors.append(f"{rel}:{lineno}: dangling tag(s) not attached to Feature/Rule/Scenario/Examples")
                pending_tags = []

            # Step lines
            if stripped.startswith(STEP_KEYWORDS):
                if in_block not in ("background", "scenario", "outline"):
                    errors.append(f"{rel}:{lineno}: step keyword outside of Background/Scenario")
                    continue
                if scenario_indent is not None and indent <= scenario_indent:
                    errors.append(f"{rel}:{lineno}: step must be indented deeper than Scenario/Background")
                if not block_has_step and (stripped.startswith("And ") or stripped.startswith("But ")):
                    errors.append(f"{rel}:{lineno}: '{stripped.split()[0]}' cannot be the first step of a block")
                block_has_step = True
                if in_block == "outline":
                    outline_placeholders.update(PLACEHOLDER_RE.findall(stripped))
                continue

            # Description lines after Feature: or Rule:
            if in_block == "feature_desc":
                if indent <= feature_indent:
                    errors.append(f"{rel}:{lineno}: Feature description must be indented deeper than Feature")
                continue
            if in_block == "rule_desc":
                if rule_indent is not None and indent <= rule_indent:
                    errors.append(f"{rel}:{lineno}: Rule description must be indented deeper than Rule")
                continue

            errors.append(f"{rel}:{lineno}: unexpected Gherkin syntax: '{stripped}'")

        if pending_tags:
            errors.append(f"{rel}:{pending_tags[0][0]}: trailing tag(s) at end of file")
        close_outline()

    check_contiguous("SC", sc_nums, rel_str(features_dir, root), errors)
    return req_to_scs, all_scs, sc_nums


def check_bidirectional_traceability(
    srs_req_to_scs: dict[str, set[str]],
    feature_req_to_scs: dict[str, set[str]],
    feature_all_scs: set[str],
    errors: list[str],
) -> None:
    srs_reqs = set(srs_req_to_scs.keys())
    feature_reqs = set(feature_req_to_scs.keys())

    missing_in_features = sorted(srs_reqs - feature_reqs)
    for req_id in missing_in_features:
        errors.append(f"traceability: {req_id} defined in docs/spec/srs.md is not tagged in any .feature file")

    unknown_in_features = sorted(feature_reqs - srs_reqs)
    for req_id in unknown_in_features:
        errors.append(f"traceability: @{req_id} in features/*.feature is not defined in docs/spec/srs.md")

    srs_all_scs: set[str] = set()
    for scs in srs_req_to_scs.values():
        srs_all_scs.update(scs)

    for sc_id in sorted(srs_all_scs - feature_all_scs):
        errors.append(f"traceability: {sc_id} referenced in docs/spec/srs.md does not exist in features/*.feature")

    for sc_id in sorted(feature_all_scs - srs_all_scs):
        errors.append(f"traceability: @{sc_id} in features/*.feature is not referenced in docs/spec/srs.md")

    for req_id in sorted(srs_reqs & feature_reqs):
        srs_scs = srs_req_to_scs[req_id]
        feat_scs = feature_req_to_scs[req_id]
        only_in_srs = sorted(srs_scs - feat_scs)
        only_in_feat = sorted(feat_scs - srs_scs)
        if only_in_srs:
            errors.append(
                f"traceability: {req_id} lists {', '.join(only_in_srs)} in docs/spec/srs.md "
                f"but those scenarios lack @{req_id} in features/*.feature"
            )
        if only_in_feat:
            errors.append(
                f"traceability: {req_id} is tagged on {', '.join(only_in_feat)} in features/*.feature "
                f"but missing from '受け入れシナリオ' of {req_id} in docs/spec/srs.md"
            )


def check_config_schema_yaml(config_schema_path: Path, root: Path, errors: list[str]) -> int:
    rel = rel_str(config_schema_path, root)
    if not config_schema_path.is_file():
        errors.append(f"{rel}: required file does not exist")
        return 0

    lines = config_schema_path.read_text(encoding="utf-8").splitlines()
    in_yaml = False
    fence_char = ""
    fence_len = 0
    block_start = 0
    block_lines: list[str] = []
    yaml_count = 0

    for lineno, line in enumerate(lines, start=1):
        stripped = line.strip()
        if not in_yaml:
            m = re.match(r"^(`{3,}|~{3,})\s*(yaml|yml)\s*$", stripped, re.IGNORECASE)
            if m:
                in_yaml = True
                fence_char = m.group(1)[0]
                fence_len = len(m.group(1))
                block_start = lineno
                block_lines = []
        else:
            if re.match(rf"^{re.escape(fence_char)}{{{fence_len},}}\s*$", stripped):
                yaml_count += 1
                yaml_text = "\n".join(block_lines)
                try:
                    parsed = yaml.safe_load(yaml_text)
                    if parsed is None:
                        errors.append(f"{rel}:{block_start}: YAML code block parsed to empty/None")
                except yaml.YAMLError as exc:
                    errors.append(f"{rel}:{block_start}: invalid YAML block: {exc}")
                in_yaml = False
                block_lines = []
            else:
                block_lines.append(line)

    if in_yaml:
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
    # Strip optional title: path "title" or path 'title'
    parts = target.split(None, 1)
    return parts[0] if parts else ""


def check_markdown_links(root: Path, errors: list[str]) -> int:
    checked_links = 0
    root_resolved = root.resolve()

    for md_path in iter_markdown_files(root):
        rel = rel_str(md_path, root)
        lines = md_path.read_text(encoding="utf-8").splitlines()
        in_fence = False
        fence_char = ""
        fence_len = 0

        for lineno, line in enumerate(lines, start=1):
            stripped = line.strip()
            if not in_fence:
                m = re.match(r"^(`{3,}|~{3,})", stripped)
                if m:
                    in_fence = True
                    fence_char = m.group(1)[0]
                    fence_len = len(m.group(1))
                    continue
            else:
                if re.match(rf"^{re.escape(fence_char)}{{{fence_len},}}\s*$", stripped):
                    in_fence = False
                continue

            scrubbed = INLINE_CODE_RE.sub("", line)
            for match in MD_LINK_RE.finditer(scrubbed):
                target = extract_link_target(match.group(1))
                if not target or target.startswith("#") or EXTERNAL_SCHEME_RE.match(target):
                    continue

                path_part = target.split("#", 1)[0].split("?", 1)[0]
                path_part = unquote(path_part)
                if not path_part:
                    continue

                checked_links += 1
                if path_part.startswith("/"):
                    resolved = (root_resolved / path_part.lstrip("/")).resolve()
                else:
                    resolved = (md_path.parent / path_part).resolve()

                try:
                    resolved.relative_to(root_resolved)
                except ValueError:
                    errors.append(f"{rel}:{lineno}: relative link escapes repository root: '{target}'")
                    continue

                if not resolved.exists():
                    errors.append(f"{rel}:{lineno}: broken relative link '{target}'")

    return checked_links


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Check worksteal documentation and spec consistency.")
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Repository root directory (defaults to parent of scripts/).",
    )
    args = parser.parse_args(argv)
    root = args.root.resolve()

    errors: list[str] = []

    srs_req_to_scs, srs_req_nums = parse_srs(root / "docs" / "spec" / "srs.md", root, errors)
    feature_req_to_scs, feature_all_scs, sc_nums = parse_and_check_features(
        root / "features", root, errors
    )
    check_bidirectional_traceability(srs_req_to_scs, feature_req_to_scs, feature_all_scs, errors)
    yaml_blocks = check_config_schema_yaml(root / "docs" / "design" / "config-schema.md", root, errors)
    checked_links = check_markdown_links(root, errors)

    if errors:
        print(f"FAILED: {len(errors)} documentation consistency violation(s) found:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print(
        "OK: docs consistency checks passed "
        f"(REQs={len(srs_req_nums)}, SCs={len(sc_nums)}, "
        f"yaml_blocks={yaml_blocks}, md_links={checked_links})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
