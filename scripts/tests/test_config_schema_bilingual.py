"""Tests and negative controls for bilingual config-schema YAML sync checks."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from docs_consistency.markdown import check_config_schema_yaml

SAMPLE_BLOCK_1 = """\
schema_version: 1
daemon:
  dry_run: false
  tick_interval_sec: 10
global_limits:
  max_kern_num_files_ratio: 0.50
"""

SAMPLE_BLOCK_2 = """\
schema_version: 1
repositories:
  - repo: ideo-plus/worksteal
    max_workers: 2
"""


class ConfigSchemaBilingualYamlTest(unittest.TestCase):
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

    def check(self) -> tuple[int, list[str]]:
        errors: list[str] = []
        count = check_config_schema_yaml(
            self.root / "docs" / "design" / "config-schema.md",
            self.root,
            errors,
        )
        return count, errors

    def test_matching_en_and_ja_yaml_blocks_pass(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{SAMPLE_BLOCK_1}```\n\n```yaml\n{SAMPLE_BLOCK_2}```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            f"# スキーマ\n\n```yaml\n{SAMPLE_BLOCK_1}```\n\n```yaml\n{SAMPLE_BLOCK_2}```\n",
        )
        count, errors = self.check()
        self.assertEqual(errors, [])
        self.assertEqual(count, 2)

    def test_real_repo_config_schema_pair_passes(self) -> None:
        repo_root = Path(__file__).resolve().parent.parent.parent
        errors: list[str] = []
        count = check_config_schema_yaml(
            repo_root / "docs" / "design" / "config-schema.md",
            repo_root,
            errors,
        )
        self.assertEqual(errors, [])
        self.assertEqual(count, 2)

    def test_block_count_mismatch_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{SAMPLE_BLOCK_1}```\n\n```yaml\n{SAMPLE_BLOCK_2}```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            f"# スキーマ\n\n```yaml\n{SAMPLE_BLOCK_1}```\n",
        )
        count, errors = self.check()
        self.assertEqual(count, 2)
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block count mismatch", errors[0])
        self.assertIn("en=2, ja=1", errors[0])

    def test_value_mismatch_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{SAMPLE_BLOCK_1}```\n",
        )
        ja_changed = SAMPLE_BLOCK_1.replace(
            "tick_interval_sec: 10", "tick_interval_sec: 20"
        )
        self.write(
            "docs/design/config-schema.ja.md",
            f"# スキーマ\n\n```yaml\n{ja_changed}```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block #1 structure differs", errors[0])

    def test_key_mismatch_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{SAMPLE_BLOCK_2}```\n",
        )
        ja_changed = SAMPLE_BLOCK_2.replace("max_workers: 2", "worker_limit: 2")
        self.write(
            "docs/design/config-schema.ja.md",
            f"# スキーマ\n\n```yaml\n{ja_changed}```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block #1 structure differs", errors[0])

    def test_scalar_type_mismatch_bool_vs_int_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            "# Schema\n\n```yaml\nflag: true\n```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\nflag: 1\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block #1 structure differs", errors[0])

    def test_invalid_ja_yaml_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{SAMPLE_BLOCK_1}```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\nschema_version: [unclosed\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("docs/design/config-schema.ja.md", errors[0])
        self.assertIn("invalid YAML block", errors[0])

    def test_empty_ja_yaml_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{SAMPLE_BLOCK_1}```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\n# comment only\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("docs/design/config-schema.ja.md", errors[0])
        self.assertIn("parsed to empty/None", errors[0])

    def test_missing_ja_file_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{SAMPLE_BLOCK_1}```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("docs/design/config-schema.ja.md", errors[0])
        self.assertIn("required file does not exist", errors[0])

    def test_mapping_key_type_mismatch_bool_vs_int_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            "# Schema\n\n```yaml\ntrue: x\n```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\n1: x\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block #1 structure differs", errors[0])

    def test_self_referential_yaml_nodes_do_not_crash_and_detect_diff(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            "# Schema\n\n```yaml\nnode: &node [*node]\n```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\nnode: &node [*node]\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(errors, [])

        self.write(
            "docs/design/config-schema.md",
            "# Schema\n\n```yaml\nnode: &node [*node, 1]\n```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\nnode: &node [*node, 2]\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block #1 structure differs", errors[0])

    def test_shared_alias_dag_avoids_exponential_blowup(self) -> None:
        lines = ["a0: &a0 [1, 2]"]
        for i in range(1, 25):
            lines.append(f"a{i}: &a{i} [*a{i - 1}, *a{i - 1}]")
        dag_yaml = "\n".join(lines) + "\n"
        self.write(
            "docs/design/config-schema.md",
            f"# Schema\n\n```yaml\n{dag_yaml}```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            f"# スキーマ\n\n```yaml\n{dag_yaml}```\n",
        )
        _, errors = self.check()
        self.assertEqual(errors, [])

        diff_dag_yaml = dag_yaml.replace("[1, 2]", "[1, 3]", 1)
        self.write(
            "docs/design/config-schema.ja.md",
            f"# スキーマ\n\n```yaml\n{diff_dag_yaml}```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block #1 structure differs", errors[0])

    def test_yaml_set_element_type_mismatch_bool_vs_int_fails(self) -> None:
        self.write(
            "docs/design/config-schema.md",
            "# Schema\n\n```yaml\n!!set {true: null}\n```\n",
        )
        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\n!!set {1: null}\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("YAML block #1 structure differs", errors[0])

        self.write(
            "docs/design/config-schema.ja.md",
            "# スキーマ\n\n```yaml\n!!set {true: null}\n```\n",
        )
        _, errors = self.check()
        self.assertEqual(errors, [])


if __name__ == "__main__":
    unittest.main()
