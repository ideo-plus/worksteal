"""Tests and negative controls for bilingual SRS parsing and EN/JA sync."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from docs_consistency.srs import check_srs_bilingual_sync, parse_srs


class SrsBilingualSyncTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write(self, rel: str, text: str) -> Path:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def run_sync(self, en_text: str, ja_text: str | None) -> list[str]:
        en_path = self.write("docs/spec/srs.md", en_text)
        ja_path = self.root / "docs/spec/srs.ja.md"
        if ja_text is not None:
            self.write("docs/spec/srs.ja.md", ja_text)
        errors: list[str] = []
        en_map, _ = parse_srs(en_path, self.root, errors, lang="en")
        ja_map, _ = parse_srs(ja_path, self.root, errors, lang="ja")
        check_srs_bilingual_sync(en_map, ja_map, errors)
        return errors

    def test_exact_en_ja_match_passes(self) -> None:
        en = (
            "#### REQ-WS-001: First\n"
            "- **Acceptance Scenarios**: `SC-001`, `SC-002`\n\n"
            "#### REQ-WS-002: Second\n"
            "- **Acceptance Scenarios**: `SC-003`\n"
        )
        ja = (
            "#### REQ-WS-001：最初\n"
            "- **受け入れシナリオ**：`SC-001`, `SC-002`\n\n"
            "#### REQ-WS-002：次\n"
            "- **受け入れシナリオ**：`SC-003`\n"
        )
        self.assertEqual(self.run_sync(en, ja), [])

    def test_missing_req_in_ja_fails(self) -> None:
        en = (
            "#### REQ-WS-001: First\n"
            "- **Acceptance Scenarios**: `SC-001`\n\n"
            "#### REQ-WS-002: Second\n"
            "- **Acceptance Scenarios**: `SC-002`\n"
        )
        ja = "#### REQ-WS-001：最初\n- **受け入れシナリオ**：`SC-001`\n"
        errors = self.run_sync(en, ja)
        self.assertTrue(
            any(
                "REQ-WS-002" in e and "missing from docs/spec/srs.ja.md" in e
                for e in errors
            ),
            errors,
        )

    def test_extra_req_in_ja_fails(self) -> None:
        en = "#### REQ-WS-001: First\n- **Acceptance Scenarios**: `SC-001`\n"
        ja = (
            "#### REQ-WS-001：最初\n"
            "- **受け入れシナリオ**：`SC-001`\n\n"
            "#### REQ-WS-002：余剰\n"
            "- **受け入れシナリオ**：`SC-002`\n"
        )
        errors = self.run_sync(en, ja)
        self.assertTrue(
            any(
                "REQ-WS-002" in e and "not defined in docs/spec/srs.md" in e
                for e in errors
            ),
            errors,
        )

    def test_sc_mismatch_between_en_and_ja_fails(self) -> None:
        en = "#### REQ-WS-001: First\n- **Acceptance Scenarios**: `SC-001`, `SC-002`\n"
        ja = "#### REQ-WS-001：最初\n- **受け入れシナリオ**：`SC-001`, `SC-003`\n"
        errors = self.run_sync(en, ja)
        self.assertTrue(
            any(
                "REQ-WS-001" in e
                and "SC-002" in e
                and "missing from docs/spec/srs.ja.md" in e
                for e in errors
            ),
            errors,
        )
        self.assertTrue(
            any(
                "REQ-WS-001" in e and "SC-003" in e and "not in docs/spec/srs.md" in e
                for e in errors
            ),
            errors,
        )

    def test_en_missing_label_or_using_ja_label_fails(self) -> None:
        en_missing = "#### REQ-WS-001: First\n- **Requirement**: Something.\n"
        ja = "#### REQ-WS-001：最初\n- **受け入れシナリオ**：`SC-001`\n"
        errors_missing = self.run_sync(en_missing, ja)
        self.assertTrue(
            any("missing 'Acceptance Scenarios' line" in e for e in errors_missing),
            errors_missing,
        )

        # Zero compatibility shim: Japanese label in EN primary must fail.
        en_wrong_lang = "#### REQ-WS-001: First\n- **受け入れシナリオ**：`SC-001`\n"
        errors_wrong = self.run_sync(en_wrong_lang, ja)
        self.assertTrue(
            any("missing 'Acceptance Scenarios' line" in e for e in errors_wrong),
            errors_wrong,
        )

    def test_ja_missing_label_or_using_en_label_fails(self) -> None:
        en = "#### REQ-WS-001: First\n- **Acceptance Scenarios**: `SC-001`\n"
        ja_missing = "#### REQ-WS-001：最初\n- **要求文**：何か。\n"
        errors_missing = self.run_sync(en, ja_missing)
        self.assertTrue(
            any("missing '受け入れシナリオ' line" in e for e in errors_missing),
            errors_missing,
        )

        # Zero compatibility shim: English label in JA translation must fail.
        ja_wrong_lang = "#### REQ-WS-001：最初\n- **Acceptance Scenarios**: `SC-001`\n"
        errors_wrong = self.run_sync(en, ja_wrong_lang)
        self.assertTrue(
            any("missing '受け入れシナリオ' line" in e for e in errors_wrong),
            errors_wrong,
        )

    def test_ja_ascii_colon_is_rejected(self) -> None:
        en = "#### REQ-WS-001: First\n- **Acceptance Scenarios**: `SC-001`\n"
        ja_ascii_colon = "#### REQ-WS-001：最初\n- **受け入れシナリオ**: `SC-001`\n"
        errors = self.run_sync(en, ja_ascii_colon)
        self.assertTrue(
            any("malformed" in e and "受け入れシナリオ" in e for e in errors),
            errors,
        )

    def test_coexisting_valid_and_malformed_sc_lines_fail(self) -> None:
        en_valid = "#### REQ-WS-001: First\n- **Acceptance Scenarios**: `SC-001`\n"
        ja_valid = "#### REQ-WS-001：最初\n- **受け入れシナリオ**：`SC-001`\n"

        # JA: valid line + malformed ASCII-colon line in the same requirement.
        ja_with_ascii = f"{ja_valid}- **受け入れシナリオ**: `SC-002`\n"
        errors_ja_ascii = self.run_sync(en_valid, ja_with_ascii)
        self.assertTrue(
            any(
                "malformed" in e and "docs/spec/srs.ja.md:3" in e
                for e in errors_ja_ascii
            ),
            errors_ja_ascii,
        )

        # EN: valid line + malformed full-width-colon line in the same requirement.
        en_with_fullwidth = f"{en_valid}- **Acceptance Scenarios**：`SC-002`\n"
        errors_en_fw = self.run_sync(en_with_fullwidth, ja_valid)
        self.assertTrue(
            any("malformed" in e and "docs/spec/srs.md:3" in e for e in errors_en_fw),
            errors_en_fw,
        )

        # EN: valid line + cross-language JA label line in the same requirement.
        en_with_ja_label = f"{en_valid}- **受け入れシナリオ**：`SC-002`\n"
        errors_en_ja = self.run_sync(en_with_ja_label, ja_valid)
        self.assertTrue(
            any("malformed" in e and "docs/spec/srs.md:3" in e for e in errors_en_ja),
            errors_en_ja,
        )

        # JA: valid line + cross-language EN label line in the same requirement.
        ja_with_en_label = f"{ja_valid}- **Acceptance Scenarios**: `SC-002`\n"
        errors_ja_en = self.run_sync(en_valid, ja_with_en_label)
        self.assertTrue(
            any(
                "malformed" in e and "docs/spec/srs.ja.md:3" in e for e in errors_ja_en
            ),
            errors_ja_en,
        )

    def test_missing_ja_file_fails(self) -> None:
        en = "#### REQ-WS-001: First\n- **Acceptance Scenarios**: `SC-001`\n"
        errors = self.run_sync(en, None)
        self.assertTrue(
            any(
                "docs/spec/srs.ja.md: required file does not exist" in e for e in errors
            ),
            errors,
        )


if __name__ == "__main__":
    unittest.main()
