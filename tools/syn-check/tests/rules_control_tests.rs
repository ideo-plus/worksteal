//! Positive and negative control tests for all `fraktor-rs` 11 rules,
//! `worksteal` `WS-LINT-001`..`WS-LINT-009` rules, complexity metrics, and
//! non-suppression guarantees.

use syn_check::check_source;

fn has_rule(path: &str, src: &str, rule: &str) -> bool {
  let report = check_source(path, src);
  assert!(report.parse_failures.is_empty(), "unexpected parse failures: {:?}", report.parse_failures);
  report.violations.iter().any(|v| v.rule == rule)
}

#[test]
fn positive_clean_domain_file_passes_all_rules() {
  let src = r#"//! Clean domain primitive.

/// Positive repository key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepoKey(u32);

impl RepoKey {
  /// Returns the inner key.
  pub const fn get(self) -> u32 {
    self.0
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn returns_inner() {
    assert_eq!(RepoKey(3).get(), 3);
  }
}
"#;
  let report = check_source("crates/worksteal-domain/src/repo_key.rs", src);
  assert!(report.is_clean(), "expected clean report, got: {:?}", report.violations);
  assert_eq!(report.metrics.len(), 1);
  assert!(!report.metrics[0].functions.is_empty());
}

#[test]
fn negative_mod_file_detected() {
  let src = "//! Module.\n";
  assert!(has_rule("crates/worksteal-domain/src/foo/mod.rs", src, "mod_file"));
}

#[test]
fn negative_module_examples_missing_doc_and_inline_examples_detected() {
  let missing_doc = "/// Type.\npub struct Alpha;\n";
  assert!(has_rule("crates/worksteal-domain/src/alpha.rs", missing_doc, "module_examples"));

  let inline_examples = "//! Module.\nmod examples {}\n";
  assert!(has_rule("crates/worksteal-domain/src/alpha.rs", inline_examples, "module_examples"));
}

#[test]
fn negative_type_per_file_and_entry_file_detected() {
  let two_types = "//! Two types.\n/// First.\npub struct First;\n/// Second.\npub struct Second;\n";
  assert!(has_rule("crates/worksteal-domain/src/first.rs", two_types, "type_per_file"));

  let type_in_lib = "//! Lib.\n/// Misplaced.\npub struct Misplaced;\n";
  assert!(has_rule("crates/worksteal-domain/src/lib.rs", type_in_lib, "type_per_file"));
}

#[test]
fn negative_tests_location_detected() {
  let stray_test = "//! Module.\n#[test]\nfn loose_test() {}\n";
  assert!(has_rule("crates/worksteal-domain/src/sample.rs", stray_test, "tests_location"));
}

#[test]
fn negative_use_placement_detected() {
  let late_use = "//! Module.\n/// Alpha.\npub struct Alpha;\nuse core::fmt;\n";
  assert!(has_rule("crates/worksteal-domain/src/alpha.rs", late_use, "use_placement"));
}

#[test]
fn negative_ambiguous_suffix_detected() {
  let bad_type = "//! Module.\n/// Bad.\npub struct TaskManager;\n";
  assert!(has_rule("crates/worksteal-runtime/src/task_pool.rs", bad_type, "ambiguous_suffix"));

  let bad_file = "//! Module.\n/// Good name.\npub struct TaskPool;\n";
  assert!(has_rule("crates/worksteal-runtime/src/task_helper.rs", bad_file, "ambiguous_suffix"));
}

#[test]
fn negative_rustdoc_missing_detected() {
  let undocumented = "//! Module.\npub struct Undocumented;\n";
  assert!(has_rule("crates/worksteal-domain/src/undocumented.rs", undocumented, "rustdoc"));
}

#[test]
fn negative_module_wiring_wildcard_reexport_detected() {
  let wildcard = "//! Lib.\npub use crate::inner::*;\n";
  assert!(has_rule("crates/worksteal-domain/src/lib.rs", wildcard, "module_wiring"));
}

#[test]
fn negative_port_adaptor_boundary_detected() {
  let domain_imports_runtime = "//! Bad.\nuse worksteal_runtime::RuntimeBootstrap;\n";
  assert!(has_rule("crates/worksteal-domain/src/bad.rs", domain_imports_runtime, "port_adaptor_boundary"));

  let runtime_imports_cli = "//! Bad.\nuse worksteal_cli::CliApp;\n";
  assert!(has_rule("crates/worksteal-runtime/src/bad.rs", runtime_imports_cli, "port_adaptor_boundary"));
}

#[test]
fn negative_cfg_std_forbid_detected() {
  let std_use = "//! Bad.\nuse std::collections::BTreeMap;\n";
  assert!(has_rule("crates/worksteal-domain/src/bad.rs", std_use, "cfg_std_forbid"));

  let cfg_std = "//! Bad.\n#[cfg(feature = \"std\")]\n/// Fn.\npub fn f() {}\n";
  assert!(has_rule("crates/worksteal-domain/src/bad.rs", cfg_std, "cfg_std_forbid"));
}

#[test]
fn negative_and_positive_lock_callback() {
  let bad_cb = r#"//! Bad lock.
/// Runs callback under lock.
pub fn bad<L, F>(lock: &L, callback: F) {
  let guard = lock.lock();
  callback();
  drop(guard);
}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/lock_bad.rs", bad_cb, "lock_callback"));

  let bad_drop = r#"//! Bad drop.
/// Drops resource under lock.
pub fn bad_drop<L, T>(lock: &L, resource: T) {
  let guard = lock.lock();
  drop(resource);
  drop(guard);
}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/lock_drop.rs", bad_drop, "lock_callback"));

  let good = r#"//! Good lock.
/// Releases lock before callback.
pub fn good<L, F>(lock: &L, callback: F) {
  let guard = lock.lock();
  drop(guard);
  callback();
}
"#;
  assert!(!has_rule("crates/worksteal-runtime/src/lock_good.rs", good, "lock_callback"));
}

#[test]
fn negative_ws_lint_001_to_009() {
  // WS-LINT-001: std::io / std::time in domain
  let ws001 = "//! Bad.\nuse std::io::Write;\n";
  assert!(has_rule("crates/worksteal-domain/src/ws001.rs", ws001, "WS-LINT-001"));

  // WS-LINT-002: Mutex / RefCell / AtomicU64 / Arc in domain
  let ws002 = "//! Bad.\nuse core::cell::RefCell;\n/// Holder.\npub struct Holder(RefCell<u32>);\n";
  assert!(has_rule("crates/worksteal-domain/src/ws002.rs", ws002, "WS-LINT-002"));

  // WS-LINT-003: unsafe in domain
  let ws003 = "//! Bad.\n/// Unsafe.\npub unsafe fn danger() {}\n";
  assert!(has_rule("crates/worksteal-domain/src/ws003.rs", ws003, "WS-LINT-003"));

  // WS-LINT-004: f64 in domain
  let ws004 = "//! Bad.\n/// Ratio.\npub struct Ratio(f64);\n";
  assert!(has_rule("crates/worksteal-domain/src/ws004.rs", ws004, "WS-LINT-004"));

  // WS-LINT-005: dyn Trait in domain
  let ws005 = "//! Bad.\n/// Dynamic.\npub fn run(_x: &dyn core::fmt::Debug) {}\n";
  assert!(has_rule("crates/worksteal-domain/src/ws005.rs", ws005, "WS-LINT-005"));

  // WS-LINT-006: #[allow(...)] and unwrap() in prod
  let ws006_allow = "//! Bad.\n#[allow(clippy::all)]\n/// Fn.\npub fn f() {}\n";
  assert!(has_rule("crates/worksteal-runtime/src/ws006.rs", ws006_allow, "WS-LINT-006"));
  let ws006_unwrap = "//! Bad.\n/// Fn.\npub fn f(x: Option<u32>) -> u32 { x.unwrap() }\n";
  assert!(has_rule("crates/worksteal-runtime/src/ws006.rs", ws006_unwrap, "WS-LINT-006"));

  // WS-LINT-007: destructive git push --force in runtime
  let ws007 = r#"//! Bad git.
/// Push.
pub fn push(cmd: &mut std::process::Command) {
  cmd.args(["push", "--force"]);
}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/ws007.rs", ws007, "WS-LINT-007"));

  // WS-LINT-009: String, &str, iter combinator, high-level slice ops in domain
  let ws009_str = "//! Bad.\n/// Label.\npub fn label(_s: &str) {}\n";
  assert!(has_rule("crates/worksteal-domain/src/ws009.rs", ws009_str, "WS-LINT-009"));

  let ws009_iter = "//! Bad.\n/// Any.\npub fn any_zero(xs: &[u32]) -> bool { xs.iter().any(|x| *x == 0) }\n";
  assert!(has_rule("crates/worksteal-domain/src/ws009.rs", ws009_iter, "WS-LINT-009"));

  let ws009_slice = "//! Bad.\n/// Sort.\npub fn sort_xs(xs: &mut [u32]) { xs.sort_unstable(); }\n";
  assert!(has_rule("crates/worksteal-domain/src/ws009.rs", ws009_slice, "WS-LINT-009"));
}

#[test]
fn suppression_comments_are_never_honored() {
  let src = "//! Bad.\n// syn-check: allow(WS-LINT-004)\n/// Ratio.\npub struct Ratio(f64);\n";
  assert!(has_rule("crates/worksteal-domain/src/suppressed.rs", src, "WS-LINT-004"));
}

#[test]
fn metrics_computes_cyclomatic_and_cognitive_complexity() {
  let src = r#"//! Metrics sample.

/// Branchy function.
pub fn branchy(a: bool, b: bool, n: u32) -> u32 {
  let mut acc = 0;
  if a && b {
    let mut i = 0;
    while i < n {
      if i == 2 {
        acc += 1;
      }
      i += 1;
    }
  }
  acc
}
"#;
  let report = check_source("crates/worksteal-domain/src/metrics_sample.rs", src);
  assert!(report.is_clean(), "expected clean report, got: {:?}", report.violations);
  let func = &report.metrics[0].functions[0];
  assert_eq!(func.name, "branchy");
  assert!(func.cyclomatic >= 5, "expected cyclomatic >= 5, got {}", func.cyclomatic);
  assert!(func.cognitive >= 6, "expected cognitive >= 6, got {}", func.cognitive);
}
