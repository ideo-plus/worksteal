"""Tests and negative controls for docs_consistency.sc_test_mapping (design §4.8).

Each case builds a tiny repository in a temporary directory: Quint EN/JA READMEs
with the external-SC markers, Quint `run` lines, and Rust tests, plus checks
against the real repository pair.
"""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from docs_consistency import parse_and_check_features
from docs_consistency.sc_test_mapping import (
    check_sc_test_mapping,
    quint_numbers,
    rust_test_functions,
)

REPO_ROOT = Path(__file__).resolve().parent.parent.parent

EN_README = """# Quint

#### 3.3 Boundaries

- **Directly replayed and checked in Quint:** `SC-001`.
- **Outside the Quint model:** verified at the Imperative Shell / PBT / AST linter boundary
  - `SC-002` (`REQ-WS-002`): boundary verification (same shape as `SC-001`).

---
"""

JA_README = """# Quint

#### 3.3 境界

- **Quint 仕様で直接再生・検査済み**：`SC-001`。
- **Quint モデル外：** Imperative Shell / PBT / AST リンタ境界で検証
  - `SC-002`（`REQ-WS-002`）：境界の検証（`SC-001` と同じ形）。

---
"""

QUINT = """module t {
  run sc001FirstTest = init
}
"""

RUST = """#[test]
fn sc_002_shell_boundary() {}
"""


class ScTestMappingTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.write("verification/quint/README.md", EN_README)
        self.write("verification/quint/README.ja.md", JA_README)
        self.write("verification/quint/t.qnt", QUINT)
        self.write("crates/x/tests/t.rs", RUST)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write(self, rel: str, text: str) -> None:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def check(self) -> list[str]:
        errors: list[str] = []
        check_sc_test_mapping(self.root, {1, 2}, errors)
        return errors

    def test_the_baseline_repository_passes(self) -> None:
        self.assertEqual(self.check(), [])

    def test_a_scenario_without_any_test_fails(self) -> None:
        self.write("verification/quint/t.qnt", "module t {}\n")
        errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("SC-001: no Quint", errors[0])

    def test_a_test_naming_an_undefined_scenario_fails(self) -> None:
        self.write(
            "crates/x/src/lib.rs",
            "#[cfg(test)]\nmod tests {\n  #[test]\n  fn sc_099_typo() {}\n}\n",
        )
        errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn(
            "crates/x/src/lib.rs:4: sc_099_typo: Rust test names SC-099", errors[0]
        )

    def test_a_model_external_scenario_with_only_quint_fails(self) -> None:
        self.write(
            "crates/x/tests/t.rs",
            "// fn sc_002_only_a_comment() {}\nfn sc_002_not_a_test() {}\n",
        )
        self.write("verification/quint/t.qnt", QUINT + "run sc002ShellTest = init\n")
        errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("SC-002: outside the Quint model", errors[0])

    def test_comments_and_literals_do_not_supply_declarations(self) -> None:
        decoy = RUST.replace("002", "099")
        self.write(
            "crates/x/tests/t.rs",
            f'/* nested /* x */\n{decoy}*/\nconst S: &str = r##"\n{decoy}"##;\n' + RUST,
        )
        self.write(
            "verification/quint/t.qnt", "/*\n run sc099GhostTest = init\n*/\n" + QUINT
        )
        self.assertEqual(self.check(), [])
        self.write("crates/x/tests/t.rs", f"/*\n{RUST}*/\n")
        self.write("verification/quint/t.qnt", f"/*\n{QUINT}*/\n")
        errors = self.check()
        self.assertTrue(any("SC-001: no Quint" in e for e in errors))
        self.assertTrue(any("SC-002: outside" in e for e in errors))

    def test_quint_backslash_is_a_literal_character(self) -> None:
        self.write(
            "verification/quint/t.qnt",
            'module t {\n  val slash = "\\"\n  run sc001FirstTest = true\n  val end = "ok"\n}\n',
        )
        self.assertEqual(self.check(), [])

    def test_quint_comment_ends_at_first_closing_delimiter(self) -> None:
        self.write(
            "verification/quint/t.qnt", "/* verification/quint/*.qnt */\n" + QUINT
        )
        self.assertEqual(self.check(), [])

    def test_a_readme_without_the_marker_fails(self) -> None:
        self.write("verification/quint/README.md", "# Quint\n")
        self.assertTrue(any("no SC listed" in e for e in self.check()))

    def test_missing_ja_readme_fails(self) -> None:
        (self.root / "verification" / "quint" / "README.ja.md").unlink()
        errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn(
            "verification/quint/README.ja.md: Quint README is missing", errors[0]
        )

    def test_en_ja_external_sc_set_mismatch_fails(self) -> None:
        self.write(
            "verification/quint/README.ja.md",
            JA_README.replace("`SC-002`", "`SC-001`, `SC-002`"),
        )
        errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("external SC set mismatch", errors[0])
        self.assertIn("SC-001", errors[0])

    def test_en_wrong_colon_or_ja_marker_is_rejected(self) -> None:
        # Full-width colon on EN marker
        self.write(
            "verification/quint/README.md",
            EN_README.replace("Outside the Quint model:", "Outside the Quint model："),
        )
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC marker" in e for e in errors), errors
        )

        # Japanese marker in EN README
        self.write("verification/quint/README.md", JA_README)
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC marker" in e for e in errors), errors
        )

        # Coexisting valid EN marker and malformed JA marker
        self.write(
            "verification/quint/README.md",
            EN_README
            + "\n- **Quint モデル外：** duplicate\n  - `SC-002`（`REQ-WS-002`）：重複。\n",
        )
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC marker" in e for e in errors), errors
        )

        # Full-width colon on EN nested bullet
        self.write(
            "verification/quint/README.md",
            EN_README.replace("(`REQ-WS-002`): ", "(`REQ-WS-002`)："),
        )
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC bullet" in e for e in errors), errors
        )

    def test_ja_wrong_colon_or_en_marker_is_rejected(self) -> None:
        # ASCII colon on JA marker
        self.write(
            "verification/quint/README.ja.md",
            JA_README.replace("Quint モデル外：", "Quint モデル外:"),
        )
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC marker" in e for e in errors), errors
        )

        # English marker in JA README
        self.write("verification/quint/README.ja.md", EN_README)
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC marker" in e for e in errors), errors
        )

        # Coexisting valid JA marker and malformed EN marker
        self.write(
            "verification/quint/README.ja.md",
            JA_README
            + "\n- **Outside the Quint model:** duplicate\n  - `SC-002` (`REQ-WS-002`): dup.\n",
        )
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC marker" in e for e in errors), errors
        )

        # ASCII colon on JA nested bullet
        self.write(
            "verification/quint/README.ja.md",
            JA_README.replace("（`REQ-WS-002`）：", "（`REQ-WS-002`）: "),
        )
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC bullet" in e for e in errors), errors
        )

    def test_wrapped_continuation_lines_in_external_sc_bullets_pass(self) -> None:
        wrapped_en = """# Quint

#### 3.3 Boundaries

- **Directly replayed and checked in Quint:** `SC-001`.
- **Outside the Quint model:** verified at the Imperative Shell / PBT /
  AST linter boundary
  - `SC-002` (`REQ-WS-002`): boundary verification
    continued description (same shape as `SC-001`).

---
"""
        wrapped_ja = """# Quint

#### 3.3 境界

- **Quint 仕様で直接再生・検査済み**：`SC-001`。
- **Quint モデル外：** Imperative Shell / PBT /
  AST リンタ境界で検証
  - `SC-002`（`REQ-WS-002`）：境界の検証
    折り返された補足説明（`SC-001` と同じ形）。

---
"""
        self.write("verification/quint/README.md", wrapped_en)
        self.write("verification/quint/README.ja.md", wrapped_ja)
        self.assertEqual(self.check(), [])

        # A bullet head line with a wrong colon is still rejected even when wrapped.
        self.write(
            "verification/quint/README.md",
            wrapped_en.replace("(`REQ-WS-002`): ", "(`REQ-WS-002`)："),
        )
        errors = self.check()
        self.assertTrue(
            any("malformed external-SC bullet" in e for e in errors), errors
        )

    def test_real_repo_quint_readme_pair_passes(self) -> None:
        errors: list[str] = []
        _, _, sc_nums = parse_and_check_features(
            REPO_ROOT / "features", REPO_ROOT, errors
        )
        check_sc_test_mapping(REPO_ROOT, sc_nums, errors)
        self.assertEqual(errors, [])


class NameParsingTest(unittest.TestCase):
    def test_quint_names_cover_and_and_to_ranges(self) -> None:
        self.assertEqual(quint_numbers("008", "And009"), [8, 9])
        self.assertEqual(quint_numbers("012", "To014"), [12, 13, 14])
        self.assertEqual(quint_numbers("025", "And036"), [25, 36])
        self.assertEqual(quint_numbers("010", ""), [10])

    def test_rust_tests_are_attribute_or_proptest_functions(self) -> None:
        text = """#[test]
#[should_panic]
fn sc_001_attr() {}
fn sc_002_plain() {}
proptest! {
  #[test]
  fn sc_003_prop(x in 0..3u8) {
    let _ = x;
  }
  fn sc_004_prop_no_attr(x in 0..3u8) {}
}
fn sc_005_after_block() {}
"""
        names = [name for _, name, _ in rust_test_functions(text)]
        self.assertEqual(names, ["sc_001_attr", "sc_003_prop", "sc_004_prop_no_attr"])


if __name__ == "__main__":
    unittest.main()
