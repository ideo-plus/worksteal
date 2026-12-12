"""Negative controls for docs_consistency.sc_test_mapping (design §4.8).

Each case builds a tiny repository in a temporary directory: one feature file,
a Quint README with the "Quint モデル外" bullet, Quint `run` lines and Rust tests.
"""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from docs_consistency.sc_test_mapping import (  # noqa: E402
    check_sc_test_mapping,
    quint_numbers,
    rust_test_functions,
)

README = """# Quint

#### 3.3 境界

- **Quint 仕様で直接再生・検査済み**：`SC-001`。
- **Imperative Shell / PBT / AST リンタ境界で検証（Quint モデル外）**：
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
        self.write("verification/quint/README.md", README)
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
