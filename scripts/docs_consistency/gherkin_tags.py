"""Gherkin tag validation and REQ/SC scenario registry."""

from __future__ import annotations

import re
from dataclasses import dataclass, field

TAG_RE = re.compile(r"@([A-Za-z0-9_-]+)")
REQ_TAG_RE = re.compile(r"^REQ-WS-(\d+)$")
SC_TAG_RE = re.compile(r"^SC-(\d+)$")


@dataclass
class FeatureRegistry:
    req_to_scs: dict[str, set[str]] = field(default_factory=dict)
    all_scs: set[str] = field(default_factory=set)
    sc_nums: set[int] = field(default_factory=set)
    sc_locations: dict[str, str] = field(default_factory=dict)


def parse_tag_line(
    rel: str,
    lineno: int,
    indent: int,
    stripped: str,
    pending_tags: list[tuple[int, int, str]],
    errors: list[str],
) -> None:
    for tok in stripped.split():
        match = TAG_RE.fullmatch(tok)
        if not match:
            errors.append(f"{rel}:{lineno}: invalid tag syntax '{tok}'")
        else:
            pending_tags.append((lineno, indent, match.group(1)))


def check_pending_tag_indent(
    rel: str,
    pending_tags: list[tuple[int, int, str]],
    indent: int,
    block_name: str,
    errors: list[str],
) -> None:
    for tline, tindent, _ in pending_tags:
        if tindent != indent:
            errors.append(
                f"{rel}:{tline}: tag indent ({tindent}) "
                f"does not match {block_name} ({indent})"
            )


def register_scenario_tags(
    rel: str,
    lineno: int,
    pending_tags: list[tuple[int, int, str]],
    registry: FeatureRegistry,
    errors: list[str],
) -> None:
    sc_tags: list[str] = []
    req_tags: list[str] = []
    for _, _, tag in pending_tags:
        if SC_TAG_RE.match(tag):
            sc_tags.append(tag)
        elif REQ_TAG_RE.match(tag):
            req_tags.append(tag)

    if len(sc_tags) != 1:
        errors.append(
            f"{rel}:{lineno}: Scenario must have exactly 1 @SC-* tag "
            f"(found {len(sc_tags)})"
        )
        return

    sc_id = sc_tags[0]
    sc_match = SC_TAG_RE.match(sc_id)
    sc_num = int(sc_match.group(1)) if sc_match else 0
    if sc_id in registry.sc_locations:
        errors.append(
            f"{rel}:{lineno}: duplicate @{sc_id} "
            f"(previously defined at {registry.sc_locations[sc_id]})"
        )
    else:
        registry.sc_locations[sc_id] = f"{rel}:{lineno}"
        registry.all_scs.add(sc_id)
        registry.sc_nums.add(sc_num)

    if not req_tags:
        errors.append(
            f"{rel}:{lineno}: Scenario @{sc_id} must have at least 1 @REQ-WS-* tag"
        )
    seen_req: set[str] = set()
    for req_id in req_tags:
        if req_id in seen_req:
            errors.append(f"{rel}:{lineno}: duplicate @{req_id} on Scenario @{sc_id}")
        seen_req.add(req_id)
        registry.req_to_scs.setdefault(req_id, set()).add(sc_id)
