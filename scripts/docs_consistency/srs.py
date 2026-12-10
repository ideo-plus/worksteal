"""SRS requirement parsing and bidirectional REQ/SC traceability checks."""

from __future__ import annotations

import re
from pathlib import Path

from docs_consistency.common import FenceTracker, check_contiguous, rel_str

REQ_HEADER_RE = re.compile(r"^####\s+(REQ-WS-(\d+))\b")
SRS_SC_LINE_RE = re.compile(r"^\s*-\s+\*\*受け入れシナリオ\*\*\s*[：:]\s*(.+)$")
SC_ID_RE = re.compile(r"\b(SC-(\d+))\b")


def _record_missing_sc(
    rel: str,
    current_req: str | None,
    current_req_line: int,
    found_sc_line: bool,
    errors: list[str],
) -> None:
    if current_req is not None and not found_sc_line:
        errors.append(
            f"{rel}:{current_req_line}: {current_req} is missing '受け入れシナリオ' line"
        )


def parse_srs(
    srs_path: Path, root: Path, errors: list[str]
) -> tuple[dict[str, set[str]], set[int]]:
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
    fence = FenceTracker()

    for lineno, line in enumerate(lines, start=1):
        if fence.step(line.strip()) != "outside":
            continue

        header_match = REQ_HEADER_RE.match(line)
        if header_match:
            _record_missing_sc(
                rel, current_req, current_req_line, found_sc_line, errors
            )
            req_id = header_match.group(1)
            req_num = int(header_match.group(2))
            if req_id in req_to_scs:
                errors.append(
                    f"{rel}:{lineno}: duplicate requirement definition {req_id}"
                )
            else:
                req_to_scs[req_id] = set()
                req_nums.add(req_num)
            current_req = req_id
            current_req_line = lineno
            found_sc_line = False
            continue

        if current_req is not None and line.startswith("##"):
            _record_missing_sc(
                rel, current_req, current_req_line, found_sc_line, errors
            )
            current_req = None
            found_sc_line = False
            continue

        if current_req is None:
            continue

        sc_line_match = SRS_SC_LINE_RE.match(line)
        if not sc_line_match:
            continue

        found_sc_line = True
        scs = [m.group(1) for m in SC_ID_RE.finditer(sc_line_match.group(1))]
        if not scs:
            errors.append(
                f"{rel}:{lineno}: {current_req} has '受け入れシナリオ' line with no SC-* IDs"
            )
        req_to_scs[current_req].update(scs)

    _record_missing_sc(rel, current_req, current_req_line, found_sc_line, errors)
    check_contiguous("REQ-WS", req_nums, rel, errors)
    return req_to_scs, req_nums


def check_bidirectional_traceability(
    srs_req_to_scs: dict[str, set[str]],
    feature_req_to_scs: dict[str, set[str]],
    feature_all_scs: set[str],
    errors: list[str],
) -> None:
    srs_reqs = set(srs_req_to_scs.keys())
    feature_reqs = set(feature_req_to_scs.keys())

    for req_id in sorted(srs_reqs - feature_reqs):
        errors.append(
            f"traceability: {req_id} defined in docs/spec/srs.md "
            "is not tagged in any .feature file"
        )

    for req_id in sorted(feature_reqs - srs_reqs):
        errors.append(
            f"traceability: @{req_id} in features/*.feature "
            "is not defined in docs/spec/srs.md"
        )

    srs_all_scs: set[str] = set()
    for scs in srs_req_to_scs.values():
        srs_all_scs.update(scs)

    for sc_id in sorted(srs_all_scs - feature_all_scs):
        errors.append(
            f"traceability: {sc_id} referenced in docs/spec/srs.md "
            "does not exist in features/*.feature"
        )

    for sc_id in sorted(feature_all_scs - srs_all_scs):
        errors.append(
            f"traceability: @{sc_id} in features/*.feature "
            "is not referenced in docs/spec/srs.md"
        )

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
