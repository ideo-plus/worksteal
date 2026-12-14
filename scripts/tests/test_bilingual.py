"""Tests and negative controls for docs_consistency.bilingual."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from docs_consistency.bilingual import (
    check_bilingual_docs,
    expected_en_switcher,
    expected_ja_switcher,
)


class BilingualDocsTest(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write(self, rel: str, text: str) -> None:
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def check(self) -> tuple[int, list[str]]:
        errors: list[str] = []
        pairs = check_bilingual_docs(self.root, errors)
        return pairs, errors

    def test_valid_pairs_pass(self) -> None:
        self.write(
            "README.md",
            f"# Title\n\n{expected_en_switcher('README')}\n\nBody.\n",
        )
        self.write(
            "README.ja.md",
            f"# タイトル\n\n{expected_ja_switcher('README')}\n\n本文。\n",
        )
        self.write(
            "docs/design/policy.md",
            f"# Policy\n\n{expected_en_switcher('policy')}\n",
        )
        self.write(
            "docs/design/policy.ja.md",
            f"# 方針\n\n{expected_ja_switcher('policy')}\n",
        )

        pairs, errors = self.check()
        self.assertEqual(errors, [])
        self.assertEqual(pairs, 2)

    def test_untranslated_en_md_fails(self) -> None:
        self.write(
            "README.md",
            f"# Title\n\n{expected_en_switcher('README')}\n\nBody.\n",
        )
        self.write(
            "README.ja.md",
            f"# タイトル\n\n{expected_ja_switcher('README')}\n\n本文。\n",
        )
        self.write("docs/spec/untranslated.md", "# Untranslated\n")

        pairs, errors = self.check()
        self.assertEqual(pairs, 1)
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("missing Japanese translation", errors[0])
        self.assertIn("docs/spec/untranslated.ja.md", errors[0])

    def test_orphan_ja_file_fails(self) -> None:
        self.write(
            "docs/orphan.ja.md",
            f"# 孤立\n\n{expected_ja_switcher('orphan')}\n",
        )
        pairs, errors = self.check()
        self.assertEqual(pairs, 0)
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("orphan Japanese translation", errors[0])
        self.assertIn("docs/orphan.md", errors[0])

    def test_missing_en_switcher_fails(self) -> None:
        self.write("README.md", "# Title\n\nNo switcher here.\n")
        self.write(
            "README.ja.md",
            f"# タイトル\n\n{expected_ja_switcher('README')}\n",
        )
        pairs, errors = self.check()
        self.assertEqual(pairs, 1)
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("README.md: missing language switcher", errors[0])

    def test_missing_ja_switcher_fails(self) -> None:
        self.write(
            "README.md",
            f"# Title\n\n{expected_en_switcher('README')}\n",
        )
        self.write("README.ja.md", "# タイトル\n\n切替リンクなし。\n")
        pairs, errors = self.check()
        self.assertEqual(pairs, 1)
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("README.ja.md: missing language switcher", errors[0])

    def test_missing_both_switchers_reports_both_errors(self) -> None:
        self.write("AGENTS.md", "# Agents\n")
        self.write("AGENTS.ja.md", "# エージェント\n")
        pairs, errors = self.check()
        self.assertEqual(pairs, 1)
        self.assertEqual(len(errors), 2, errors)
        self.assertTrue(
            any("AGENTS.md: missing language switcher" in e for e in errors)
        )
        self.assertTrue(
            any("AGENTS.ja.md: missing language switcher" in e for e in errors)
        )

    def test_switcher_after_tenth_line_fails(self) -> None:
        padding = "\n".join(f"line {i}" for i in range(1, 11))
        self.write(
            "README.md",
            f"{padding}\n{expected_en_switcher('README')}\n",
        )
        self.write(
            "README.ja.md",
            f"# タイトル\n\n{expected_ja_switcher('README')}\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("README.md: missing language switcher", errors[0])

    def test_wrong_target_in_switcher_fails(self) -> None:
        self.write(
            "README.md",
            "> Language: **English** | [日本語](OTHER.ja.md)\n",
        )
        self.write(
            "README.ja.md",
            f"{expected_ja_switcher('README')}\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("README.md: missing language switcher", errors[0])


if __name__ == "__main__":
    unittest.main()
