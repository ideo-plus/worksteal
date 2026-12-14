#!/usr/bin/env python3
"""Deterministic documentation and specification consistency checker for worksteal.

Checks:
1. Bidirectional consistency and contiguous 1-based numbering between REQ-WS-*
   definitions in docs/spec/srs.md (EN primary) and @REQ-WS-* / @SC-* tags in
   features/*.feature, plus exact REQ/SC synchronization with docs/spec/srs.ja.md.
2. Gherkin syntax, indentation, keyword structure, Background scoping, Doc Strings,
   Examples/data table column counts (with escaped pipe handling), and absence of
   forbidden internal implementation terms in features/*.feature.
3. Valid YAML syntax (via yaml.safe_load) for all top-level ```yaml/```yml fenced
   blocks in docs/design/config-schema.md.
4. No broken relative inline or reference-style links across all Markdown files
   in the repository.
5. Every @SC-NNN scenario is exercised by a Quint `run scNNN…Test` or a Rust test
   `sc_NNN_…`, test names only name defined scenarios, scenarios outside the Quint
   model (verification/quint/README.md) have a Rust test, and
   verification/quint/README.ja.md lists the exact same external SCs.
6. Every Markdown document in the repository forms a valid EN/JA pair
   (`<stem>.md` + `<stem>.ja.md`) and both files declare the bidirectional
   language switcher within the first 10 lines.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path


def main(argv: list[str] | None = None) -> int:
    sys.dont_write_bytecode = True
    from docs_consistency import (
        check_bidirectional_traceability,
        check_bilingual_docs,
        check_config_schema_yaml,
        check_markdown_links,
        check_sc_test_mapping,
        check_srs_bilingual_sync,
        parse_and_check_features,
        parse_srs,
    )

    parser = argparse.ArgumentParser(
        description="Check worksteal documentation and spec consistency."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parent.parent,
        help="Repository root directory (defaults to parent of scripts/).",
    )
    args = parser.parse_args(argv)
    root = args.root.resolve()

    errors: list[str] = []

    srs_req_to_scs, srs_req_nums = parse_srs(
        root / "docs" / "spec" / "srs.md", root, errors, lang="en"
    )
    srs_ja_req_to_scs, _ = parse_srs(
        root / "docs" / "spec" / "srs.ja.md", root, errors, lang="ja"
    )
    check_srs_bilingual_sync(srs_req_to_scs, srs_ja_req_to_scs, errors)
    feature_req_to_scs, feature_all_scs, sc_nums = parse_and_check_features(
        root / "features", root, errors
    )
    check_bidirectional_traceability(
        srs_req_to_scs, feature_req_to_scs, feature_all_scs, errors
    )
    yaml_blocks = check_config_schema_yaml(
        root / "docs" / "design" / "config-schema.md", root, errors
    )
    checked_links = check_markdown_links(root, errors)
    bilingual_pairs = check_bilingual_docs(root, errors)
    mapping = check_sc_test_mapping(root, sc_nums, errors)

    if errors:
        print(
            f"FAILED: {len(errors)} documentation consistency violation(s) found:",
            file=sys.stderr,
        )
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print(
        "OK: docs consistency checks passed "
        f"(REQs={len(srs_req_nums)}, SCs={len(sc_nums)}, "
        f"yaml_blocks={yaml_blocks}, md_links={checked_links}, "
        f"bilingual_pairs={bilingual_pairs}, "
        f"sc_quint={len(mapping.quint)}, sc_rust={len(mapping.rust)})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
