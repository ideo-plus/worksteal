"""Gherkin data table, Examples table, and Scenario Outline placeholder checks."""

from __future__ import annotations

import re

PLACEHOLDER_RE = re.compile(r"<([^<>\s]+)>")


def split_table_row(stripped: str) -> list[str] | None:
    if not stripped.startswith("|") or len(stripped) < 2:
        return None

    cells: list[str] = []
    current: list[str] = []
    i = 1
    n = len(stripped)
    closed = False

    while i < n:
        ch = stripped[i]
        if ch == "\\" and i + 1 < n and stripped[i + 1] in ("|", "\\", "n"):
            current.append(ch)
            current.append(stripped[i + 1])
            i += 2
            continue
        if ch == "|":
            cells.append("".join(current).strip())
            current = []
            if i == n - 1:
                closed = True
            i += 1
            continue
        current.append(ch)
        i += 1

    if not closed or current:
        return None
    return cells


class TableAndOutlineTracker:
    """Tracks Gherkin data tables, Examples blocks, and Outline placeholders."""

    def __init__(self, rel: str, errors: list[str]) -> None:
        self.rel = rel
        self.errors = errors

        self.outline_placeholders: set[str] = set()
        self.outline_has_examples = False
        self.outline_start_line = 0

        self.examples_indent: int | None = None
        self.examples_header: list[str] | None = None
        self.examples_rows = 0
        self.examples_start_line = 0

        self.active_table_cols: int | None = None
        self.active_table_indent: int | None = None

    def reset_table(self) -> None:
        self.active_table_cols = None
        self.active_table_indent = None

    def start_outline(self, lineno: int) -> None:
        self.outline_start_line = lineno
        self.outline_placeholders = set()
        self.outline_has_examples = False

    def start_examples(self, lineno: int, indent: int) -> None:
        self.outline_has_examples = True
        self.examples_indent = indent
        self.examples_header = None
        self.examples_rows = 0
        self.examples_start_line = lineno

    def record_placeholders(self, text: str) -> None:
        self.outline_placeholders.update(PLACEHOLDER_RE.findall(text))

    def close_examples(self, in_block: str | None) -> None:
        if in_block == "examples":
            self._validate_examples_block()
        self.examples_header = None
        self.examples_rows = 0
        self.examples_indent = None

    def close_outline(self, in_block: str | None) -> None:
        self.close_examples(in_block)
        if in_block in ("outline", "examples") and not self.outline_has_examples:
            self.errors.append(
                f"{self.rel}:{self.outline_start_line}: "
                "Scenario Outline is missing an Examples section"
            )
        self.outline_placeholders = set()
        self.outline_has_examples = False

    def handle_table_row(
        self,
        lineno: int,
        indent: int,
        stripped: str,
        in_block: str | None,
        block_has_step: bool,
    ) -> None:
        cells = split_table_row(stripped)
        if cells is None or len(cells) == 0:
            self.errors.append(f"{self.rel}:{lineno}: malformed Gherkin table row")
            return

        if in_block == "examples":
            self._handle_examples_row(lineno, indent, cells)
        elif in_block in ("background", "scenario", "outline") and block_has_step:
            self._handle_step_row(lineno, indent, cells, in_block == "outline")
        else:
            self.errors.append(
                f"{self.rel}:{lineno}: table row outside of step or Examples block"
            )

    def _validate_examples_block(self) -> None:
        if self.examples_header is None:
            self.errors.append(
                f"{self.rel}:{self.examples_start_line}: "
                "Examples block is missing a table header"
            )
            return
        if self.examples_rows == 0:
            self.errors.append(
                f"{self.rel}:{self.examples_start_line}: "
                "Examples block has no data rows"
            )
            return
        missing_ph = sorted(self.outline_placeholders - set(self.examples_header))
        if missing_ph:
            self.errors.append(
                f"{self.rel}:{self.examples_start_line}: "
                "Examples table missing placeholder column(s): " + ", ".join(missing_ph)
            )

    def _handle_examples_row(self, lineno: int, indent: int, cells: list[str]) -> None:
        if self.examples_indent is not None and indent <= self.examples_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: Examples table row must be indented "
                "deeper than Examples"
            )
        if self.examples_header is None:
            self.examples_header = cells
            self.active_table_cols = len(cells)
            self.active_table_indent = indent
            return

        if len(cells) != len(self.examples_header):
            self.errors.append(
                f"{self.rel}:{lineno}: Examples row has {len(cells)} columns, "
                f"expected {len(self.examples_header)}"
            )
        if self.active_table_indent is not None and indent != self.active_table_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: inconsistent Examples table indentation "
                f"({indent} vs {self.active_table_indent})"
            )
        self.examples_rows += 1

    def _handle_step_row(
        self, lineno: int, indent: int, cells: list[str], is_outline: bool
    ) -> None:
        if is_outline:
            for cell in cells:
                self.record_placeholders(cell)
        if self.active_table_cols is None:
            self.active_table_cols = len(cells)
            self.active_table_indent = indent
            return

        if len(cells) != self.active_table_cols:
            self.errors.append(
                f"{self.rel}:{lineno}: data table row has {len(cells)} columns, "
                f"expected {self.active_table_cols}"
            )
        if self.active_table_indent is not None and indent != self.active_table_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: inconsistent data table indentation "
                f"({indent} vs {self.active_table_indent})"
            )
