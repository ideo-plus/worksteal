//! SC-033（REQ-WS-027・REQ-WS-029）：必須の関門がローカルの `scripts/check_pr.sh` と CI の両方に配線されている。
//! Lean 4 の検証・Quint の検査（型・試験・ミュータント）・MBT のコーパスとリプレイ・PBT・`syn-check`（WS-LINT）・
//! `check_docs_consistency.py`（SC と試験の機械照合を含む）のどの段を外しても、この試験が落ちる。
//! Lean 4 の `lake build` の全体と証明の検査は CI だけで流し、ローカルでは抽出のドリフト検査を流す（Issue #107）。

use std::fs;
use std::path::{Path, PathBuf};

const MUTANT_RUN: &str = r#"output=$(npx quint run --max-samples=200 --invariant="$inv" "$file" 2>&1)"#;

fn root() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
  fs::read_to_string(root().join(rel)).unwrap_or_else(|error| panic!("{rel}: {error}"))
}

/// 行頭の空白を除いた、コメントでない行のどれかが `needle` を含む。
fn wired(text: &str, needle: &str) -> bool {
  text.lines().map(str::trim_start).filter(|line| !line.starts_with('#')).any(|line| line.contains(needle))
}

fn assert_wired(file: &str, text: &str, needles: &[&str]) {
  for needle in needles {
    assert!(wired(text, needle), "{file} must run `{needle}`");
  }
}

#[test]
fn sc_033_check_pr_runs_every_required_gate() {
  let script = read("scripts/check_pr.sh");
  assert!(script.starts_with("#!/usr/bin/env bash\nset -euo pipefail\n"), "check_pr.sh stops at the first failure");
  assert_wired(
    "scripts/check_pr.sh",
    &script,
    &[
      "python3 -B scripts/check_docs_consistency.py",
      "python3 -B -m unittest discover -s scripts/tests -t scripts",
      "cargo clippy --workspace --all-targets --locked -- -D warnings",
      "cargo test --workspace --locked",
      "cargo test --quiet --locked --workspace --manifest-path tools/syn-check/Cargo.toml",
      "--manifest-path tools/syn-check/Cargo.toml -- --format json crates",
      "bash verification/lean-aeneas/scripts/extract.sh --check",
    ],
  );
}

#[test]
fn sc_033_ci_runs_every_required_gate_and_the_gate_job_needs_them_all() {
  let ci = read(".github/workflows/ci.yml");
  assert_wired(
    ".github/workflows/ci.yml",
    &ci,
    &[
      "run: python3 -B scripts/check_docs_consistency.py",
      "run: python3 -B -m unittest discover -s scripts/tests -t scripts",
      "npx quint typecheck",
      "npx quint test",
      MUTANT_RUN,
      "python3 scripts/gen_mbt_corpus.py",
      "run: cargo test --workspace --locked",
      "--manifest-path tools/syn-check/Cargo.toml -- --format json crates",
      "run: bash verification/lean-aeneas/scripts/verify.sh",
    ],
  );
  let gate = ci.split("\n  ci-gate:\n").nth(1).expect("the ci-gate job");
  for job in ["docs-and-spec-check", "quint-check", "rust-check", "syn-check", "aislop-check", "lean-verify-gate"] {
    assert!(gate.contains(&format!("      - {job}\n")), "ci-gate needs {job}");
  }
}

#[test]
fn sc_033_mbt_and_pbt_suites_exist_where_cargo_test_runs_them() {
  let runtime = root().join("crates/worksteal-runtime/tests");
  assert!(runtime.join("mbt/main.rs").is_file(), "the ITF MBT replay suite");
  let traces = fs::read_dir(root().join("verification/quint/traces")).expect("the committed ITF corpus").count();
  assert!(traces > 0, "the ITF corpus is committed");
  let proptest = fs::read_dir(&runtime)
    .expect("runtime tests")
    .filter_map(Result::ok)
    .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "rs"))
    .any(|entry| fs::read_to_string(entry.path()).is_ok_and(|text| text.contains("proptest!")));
  assert!(proptest, "property-based tests run under cargo test");
}

#[test]
fn sc_033_a_mutant_label_without_the_invocation_does_not_cover_the_gate() {
  let ci = read(".github/workflows/ci.yml");
  let without_run = ci.replace(MUTANT_RUN, "");
  assert!(without_run.contains("::group::quint mutant"));
  assert!(!wired(&without_run, MUTANT_RUN));
}
