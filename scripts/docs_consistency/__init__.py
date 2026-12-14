"""Modular checks for worksteal documentation and specification consistency."""

from __future__ import annotations

from docs_consistency.bilingual import check_bilingual_docs
from docs_consistency.gherkin import parse_and_check_features, split_table_row
from docs_consistency.markdown import check_config_schema_yaml, check_markdown_links
from docs_consistency.sc_test_mapping import check_sc_test_mapping
from docs_consistency.srs import (
    check_bidirectional_traceability,
    check_srs_bilingual_sync,
    parse_srs,
)

__all__ = [
    "check_bidirectional_traceability",
    "check_bilingual_docs",
    "check_config_schema_yaml",
    "check_markdown_links",
    "check_sc_test_mapping",
    "check_srs_bilingual_sync",
    "parse_and_check_features",
    "parse_srs",
    "split_table_row",
]
