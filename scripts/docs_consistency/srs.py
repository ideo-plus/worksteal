"""SRS requirement parsing, EN/JA synchronization, and bidirectional REQ/SC traceability checks."""

from __future__ import annotations

import re
from pathlib import Path
from typing import Literal

from docs_consistency.common import FenceTracker, check_contiguous, rel_str

SrsLang = Literal["en", "ja"]

REQ_HEADER_RE = re.compile(r"^####\s+(REQ-WS-(\d+))\b")
SRS_EN_SC_LINE_RE = re.compile(r"^\s*-\s+\*\*Acceptance Scenarios\*\*\s*:\s*(.+)$")
SRS_JA_SC_LINE_RE = re.compile(r"^\s*-\s+\*\*受け入れシナリオ\*\*\s*：\s*(.+)$")
SRS_ANY_SC_LABEL_RE = re.compile(
    r"^\s*-\s+\*\*(?:acceptance\s+scenarios|受け入れシナリオ)\*\*(?:\s|$|[：:])",
    re.IGNORECASE,
)
SC_ID_RE = re.compile(r"\b(SC-(\d+))\b")

_SC_LINE_SPECS: dict[SrsLang, tuple[re.Pattern[str], str, str]] = {
    "en": (SRS_EN_SC_LINE_RE, "Acceptance Scenarios", ":"),
    "ja": (SRS_JA_SC_LINE_RE, "受け入れシナリオ", "："),
}


def _record_missing_sc(
    rel: str,
    current_req: str | None,
    current_req_line: int,
    found_sc_line: bool,
    sc_label: str,
    errors: list[str],
) -> None:
    if current_req is not None and not found_sc_line:
        errors.append(
            f"{rel}:{current_req_line}: {current_req} is missing '{sc_label}' line"
        )


def parse_srs(
    srs_path: Path,
    root: Path,
    errors: list[str],
    *,
    lang: SrsLang = "en",
) -> tuple[dict[str, set[str]], set[int]]:
    if lang not in _SC_LINE_SPECS:
        raise ValueError(f"Unsupported SRS language: {lang!r}")
    sc_line_re, sc_label, sc_colon = _SC_LINE_SPECS[lang]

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
                rel, current_req, current_req_line, found_sc_line, sc_label, errors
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
                rel, current_req, current_req_line, found_sc_line, sc_label, errors
            )
            current_req = None
            found_sc_line = False
            continue

        if current_req is None:
            continue

        sc_line_match = sc_line_re.match(line)
        if not sc_line_match:
            if SRS_ANY_SC_LABEL_RE.match(line):
                errors.append(
                    f"{rel}:{lineno}: {current_req} has malformed '{sc_label}' line "
                    f"(expected '- **{sc_label}**{sc_colon} ...')"
                )
            continue

        found_sc_line = True
        scs = [m.group(1) for m in SC_ID_RE.finditer(sc_line_match.group(1))]
        if not scs:
            errors.append(
                f"{rel}:{lineno}: {current_req} has '{sc_label}' line with no SC-* IDs"
            )
        req_to_scs[current_req].update(scs)

    _record_missing_sc(
        rel, current_req, current_req_line, found_sc_line, sc_label, errors
    )
    check_contiguous("REQ-WS", req_nums, rel, errors)
    return req_to_scs, req_nums


def check_srs_bilingual_sync(
    en_req_to_scs: dict[str, set[str]],
    ja_req_to_scs: dict[str, set[str]],
    errors: list[str],
) -> None:
    """Verify exact REQ and per-REQ SC equality between srs.md (EN) and srs.ja.md (JA)."""
    en_reqs = set(en_req_to_scs.keys())
    ja_reqs = set(ja_req_to_scs.keys())

    for req_id in sorted(en_reqs - ja_reqs):
        errors.append(
            f"bilingual-srs: {req_id} defined in docs/spec/srs.md "
            "is missing from docs/spec/srs.ja.md"
        )

    for req_id in sorted(ja_reqs - en_reqs):
        errors.append(
            f"bilingual-srs: {req_id} defined in docs/spec/srs.ja.md "
            "is not defined in docs/spec/srs.md"
        )

    for req_id in sorted(en_reqs & ja_reqs):
        en_scs = en_req_to_scs[req_id]
        ja_scs = ja_req_to_scs[req_id]
        only_in_en = sorted(en_scs - ja_scs)
        only_in_ja = sorted(ja_scs - en_scs)
        if only_in_en:
            errors.append(
                f"bilingual-srs: {req_id} lists {', '.join(only_in_en)} in docs/spec/srs.md "
                "but missing from docs/spec/srs.ja.md"
            )
        if only_in_ja:
            errors.append(
                f"bilingual-srs: {req_id} lists {', '.join(only_in_ja)} in docs/spec/srs.ja.md "
                "but not in docs/spec/srs.md"
            )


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
                f"but missing from 'Acceptance Scenarios' of {req_id} in docs/spec/srs.md"
            )
