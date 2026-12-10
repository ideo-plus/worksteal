"""Gherkin feature file syntax, structure, and tag validation."""

from __future__ import annotations

import re
from pathlib import Path

from docs_consistency.common import check_contiguous, rel_str
from docs_consistency.gherkin_tables import (
    TableAndOutlineTracker,
    split_table_row,
)
from docs_consistency.gherkin_tags import (
    FeatureRegistry,
    check_pending_tag_indent,
    parse_tag_line,
    register_scenario_tags,
)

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


class _FeatureFileChecker:
    """Line-by-line validator for a single .feature file."""

    def __init__(self, rel: str, errors: list[str], registry: FeatureRegistry) -> None:
        self.rel = rel
        self.errors = errors
        self.registry = registry
        self.tables = TableAndOutlineTracker(rel, errors)

        self.feature_indent: int | None = None
        self.rule_indent: int | None = None
        self.scenario_indent: int | None = None
        self.in_block: str | None = None
        self.block_has_step = False
        self.pending_tags: list[tuple[int, int, str]] = []

        self.scope_has_background = False
        self.scope_has_scenario = False

        self.in_docstring = False
        self.docstring_delim = ""
        self.docstring_start_line = 0

    def check_lines(self, lines: list[str]) -> None:
        for lineno, raw_line in enumerate(lines, start=1):
            self._process_line(lineno, raw_line)
        self._finalize()

    def _finalize(self) -> None:
        if self.in_docstring:
            self.errors.append(
                f"{self.rel}:{self.docstring_start_line}: unclosed Doc String"
            )
        if self.pending_tags:
            self.errors.append(
                f"{self.rel}:{self.pending_tags[0][0]}: trailing tag(s) at end of file"
            )
        self.tables.close_outline(self.in_block)

    def _process_line(self, lineno: int, raw_line: str) -> None:
        forbidden_match = FORBIDDEN_GHERKIN_RE.search(raw_line)
        if forbidden_match:
            self.errors.append(
                f"{self.rel}:{lineno}: forbidden internal implementation term "
                f"'{forbidden_match.group(0)}'"
            )

        stripped = raw_line.strip()
        if self.in_docstring:
            self._handle_docstring_line(raw_line, stripped)
            return

        if "\t" in raw_line:
            self.errors.append(
                f"{self.rel}:{lineno}: tab character in indentation is not allowed"
            )

        if not stripped:
            self.tables.reset_table()
            return
        if stripped.startswith("#"):
            return

        indent = len(raw_line) - len(raw_line.lstrip(" "))
        if stripped.startswith('"""') or stripped.startswith("```"):
            self._open_docstring(lineno, stripped)
            return
        if stripped.startswith("@"):
            self.tables.reset_table()
            parse_tag_line(
                self.rel, lineno, indent, stripped, self.pending_tags, self.errors
            )
            return
        if stripped.startswith("|"):
            self.tables.handle_table_row(
                lineno, indent, stripped, self.in_block, self.block_has_step
            )
            return

        self.tables.reset_table()
        self._dispatch_statement(lineno, indent, stripped)

    def _handle_docstring_line(self, raw_line: str, stripped: str) -> None:
        if stripped == self.docstring_delim:
            self.in_docstring = False
            self.docstring_delim = ""
        elif self.in_block == "outline":
            self.tables.record_placeholders(raw_line)

    def _open_docstring(self, lineno: int, stripped: str) -> None:
        delim = stripped[:3]
        if (
            self.in_block in ("background", "scenario", "outline")
            and self.block_has_step
        ):
            self.tables.reset_table()
            self.in_docstring = True
            self.docstring_delim = delim
            self.docstring_start_line = lineno
        else:
            self.errors.append(f"{self.rel}:{lineno}: Doc String must follow a step")

    def _dispatch_statement(self, lineno: int, indent: int, stripped: str) -> None:
        if stripped.startswith("Feature:"):
            self._handle_feature(lineno, indent)
            return
        if self.feature_indent is None:
            self.errors.append(
                f"{self.rel}:{lineno}: content before Feature declaration"
            )
            return
        if stripped.startswith("Rule:"):
            self._handle_rule(lineno, indent)
            return
        if stripped.startswith("Background:"):
            self._handle_background(lineno, indent)
            return
        if stripped.startswith("Scenario:") or stripped.startswith("Scenario Outline:"):
            self._handle_scenario(
                lineno, indent, stripped.startswith("Scenario Outline:")
            )
            return
        if stripped.startswith("Examples:"):
            self._handle_examples(lineno, indent)
            return

        if self.pending_tags:
            self.errors.append(
                f"{self.rel}:{lineno}: dangling tag(s) not attached to "
                "Feature/Rule/Scenario/Examples"
            )
            self.pending_tags = []

        if stripped.startswith(STEP_KEYWORDS):
            self._handle_step(lineno, indent, stripped)
            return
        self._handle_description_or_error(lineno, indent, stripped)

    def _handle_feature(self, lineno: int, indent: int) -> None:
        if self.feature_indent is not None:
            self.errors.append(
                f"{self.rel}:{lineno}: multiple Feature declarations in one file"
            )
        if indent != 0:
            self.errors.append(
                f"{self.rel}:{lineno}: Feature must be at column 0 "
                f"(found indent {indent})"
            )
        check_pending_tag_indent(
            self.rel, self.pending_tags, indent, "Feature", self.errors
        )
        self.pending_tags = []
        self.feature_indent = indent
        self.scope_has_background = False
        self.scope_has_scenario = False
        self.in_block = "feature_desc"

    def _handle_rule(self, lineno: int, indent: int) -> None:
        self.tables.close_outline(self.in_block)
        if self.feature_indent is not None and indent <= self.feature_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: Rule must be indented deeper than Feature"
            )
        check_pending_tag_indent(
            self.rel, self.pending_tags, indent, "Rule", self.errors
        )
        self.pending_tags = []
        self.rule_indent = indent
        self.scenario_indent = None
        self.scope_has_background = False
        self.scope_has_scenario = False
        self.in_block = "rule_desc"
        self.block_has_step = False

    def _handle_background(self, lineno: int, indent: int) -> None:
        self.tables.close_outline(self.in_block)
        parent_indent = (
            self.rule_indent if self.rule_indent is not None else self.feature_indent
        )
        if parent_indent is not None and indent <= parent_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: Background must be indented deeper "
                "than parent block"
            )
        if self.scope_has_background:
            self.errors.append(
                f"{self.rel}:{lineno}: duplicate Background in the same "
                "Feature/Rule scope"
            )
        if self.scope_has_scenario:
            self.errors.append(
                f"{self.rel}:{lineno}: Background must appear before any "
                "Scenario in its scope"
            )
        if self.pending_tags:
            self.errors.append(f"{self.rel}:{lineno}: Background cannot have tags")
            self.pending_tags = []
        self.scope_has_background = True
        self.scenario_indent = indent
        self.in_block = "background"
        self.block_has_step = False

    def _handle_scenario(self, lineno: int, indent: int, is_outline: bool) -> None:
        self.tables.close_outline(self.in_block)
        self.scope_has_scenario = True
        parent_indent = (
            self.rule_indent if self.rule_indent is not None else self.feature_indent
        )
        if parent_indent is not None and indent <= parent_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: Scenario must be indented deeper "
                "than enclosing Feature/Rule"
            )
        check_pending_tag_indent(
            self.rel, self.pending_tags, indent, "Scenario", self.errors
        )
        register_scenario_tags(
            self.rel, lineno, self.pending_tags, self.registry, self.errors
        )

        self.pending_tags = []
        self.scenario_indent = indent
        self.in_block = "outline" if is_outline else "scenario"
        self.block_has_step = False
        if is_outline:
            self.tables.start_outline(lineno)

    def _handle_examples(self, lineno: int, indent: int) -> None:
        if self.in_block not in ("outline", "examples"):
            self.errors.append(
                f"{self.rel}:{lineno}: Examples outside of Scenario Outline"
            )
            self.pending_tags = []
            return
        if self.in_block == "examples":
            self.tables.close_examples(self.in_block)
        if self.scenario_indent is not None and indent <= self.scenario_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: Examples must be indented deeper "
                "than Scenario Outline"
            )
        check_pending_tag_indent(
            self.rel, self.pending_tags, indent, "Examples", self.errors
        )
        self.pending_tags = []
        self.in_block = "examples"
        self.tables.start_examples(lineno, indent)

    def _handle_step(self, lineno: int, indent: int, stripped: str) -> None:
        if self.in_block not in ("background", "scenario", "outline"):
            self.errors.append(
                f"{self.rel}:{lineno}: step keyword outside of Background/Scenario"
            )
            return
        if self.scenario_indent is not None and indent <= self.scenario_indent:
            self.errors.append(
                f"{self.rel}:{lineno}: step must be indented deeper "
                "than Scenario/Background"
            )
        if not self.block_has_step and (
            stripped.startswith("And ") or stripped.startswith("But ")
        ):
            self.errors.append(
                f"{self.rel}:{lineno}: '{stripped.split()[0]}' "
                "cannot be the first step of a block"
            )
        self.block_has_step = True
        if self.in_block == "outline":
            self.tables.record_placeholders(stripped)

    def _handle_description_or_error(
        self, lineno: int, indent: int, stripped: str
    ) -> None:
        if self.in_block == "feature_desc":
            if self.feature_indent is not None and indent <= self.feature_indent:
                self.errors.append(
                    f"{self.rel}:{lineno}: Feature description must be indented "
                    "deeper than Feature"
                )
            return
        if self.in_block == "rule_desc":
            if self.rule_indent is not None and indent <= self.rule_indent:
                self.errors.append(
                    f"{self.rel}:{lineno}: Rule description must be indented "
                    "deeper than Rule"
                )
            return
        self.errors.append(
            f"{self.rel}:{lineno}: unexpected Gherkin syntax: '{stripped}'"
        )


def parse_and_check_features(
    features_dir: Path, root: Path, errors: list[str]
) -> tuple[dict[str, set[str]], set[str], set[int]]:
    registry = FeatureRegistry()

    if not features_dir.is_dir():
        errors.append(
            f"{rel_str(features_dir, root)}: features directory does not exist"
        )
        return registry.req_to_scs, registry.all_scs, registry.sc_nums

    feature_files = sorted(features_dir.glob("*.feature"))
    if not feature_files:
        errors.append(f"{rel_str(features_dir, root)}: no .feature files found")
        return registry.req_to_scs, registry.all_scs, registry.sc_nums

    for fpath in feature_files:
        rel = rel_str(fpath, root)
        lines = fpath.read_text(encoding="utf-8").splitlines()
        _FeatureFileChecker(rel, errors, registry).check_lines(lines)

    check_contiguous("SC", registry.sc_nums, rel_str(features_dir, root), errors)
    return registry.req_to_scs, registry.all_scs, registry.sc_nums


__all__ = ["parse_and_check_features", "split_table_row"]
