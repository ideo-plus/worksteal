"""Shared helpers for documentation and specification consistency checks."""

from __future__ import annotations

import re
from pathlib import Path

FENCE_OPEN_RE = re.compile(r"^(`{3,}|~{3,})(.*)$")


class FenceTracker:
    """Tracks Markdown fenced code block state line by line."""

    def __init__(self) -> None:
        self.in_fence = False
        self.fence_char = ""
        self.fence_len = 0
        self.info = ""

    def step(self, stripped: str) -> str:
        """Advance fence state and return 'open', 'close', 'inside', or 'outside'."""
        if not self.in_fence:
            match = FENCE_OPEN_RE.match(stripped)
            if not match:
                return "outside"
            self.in_fence = True
            self.fence_char = match.group(1)[0]
            self.fence_len = len(match.group(1))
            self.info = match.group(2)
            return "open"

        close_re = rf"^{re.escape(self.fence_char)}{{{self.fence_len},}}\s*$"
        if re.match(close_re, stripped):
            self.in_fence = False
            self.fence_char = ""
            self.fence_len = 0
            self.info = ""
            return "close"
        return "inside"


def rel_str(path: Path, root: Path) -> str:
    try:
        return path.relative_to(root).as_posix()
    except ValueError:
        return path.as_posix()


def check_contiguous(
    prefix: str, nums: set[int], location: str, errors: list[str]
) -> None:
    if not nums:
        errors.append(f"{location}: no {prefix}-* IDs found")
        return

    invalid = sorted(n for n in nums if n <= 0)
    if invalid:
        invalid_fmt = ", ".join(f"{prefix}-{n:03d}" for n in invalid)
        errors.append(
            f"{location}: {prefix}-* IDs must start at 1; invalid: {invalid_fmt}"
        )

    positives = sorted(n for n in nums if n > 0)
    if not positives:
        return

    missing_ranges: list[str] = []
    expected_next = 1
    for n in positives:
        if n > expected_next:
            start = expected_next
            end = n - 1
            if start == end:
                missing_ranges.append(f"{prefix}-{start:03d}")
            else:
                missing_ranges.append(f"{prefix}-{start:03d}..{prefix}-{end:03d}")
        expected_next = n + 1

    if missing_ranges:
        errors.append(
            f"{location}: non-contiguous {prefix}-* IDs; "
            f"missing: {', '.join(missing_ranges)}"
        )
