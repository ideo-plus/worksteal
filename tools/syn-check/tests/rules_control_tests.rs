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

#[test]
fn rev13_001_ws_lint_006_detects_stmt_expr_expect_and_cfg_attr_allow() {
  let stmt_allow = r#"//! Bad stmt allow.
/// Fn.
pub fn f() {
  #[allow(unused_variables)]
  let x = 1;
  let _ = x;
}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/stmt_allow.rs", stmt_allow, "WS-LINT-006"));

  let expr_expect = r#"//! Bad expect.
/// Fn.
pub fn f() -> u32 {
  #[expect(clippy::needless_return)]
  return 1;
}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/expr_expect.rs", expr_expect, "WS-LINT-006"));

  let cfg_attr_allow = r#"//! Bad cfg_attr allow.
#[cfg_attr(not(test), allow(clippy::all))]
/// Fn.
pub fn f() {}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/cfg_attr_allow.rs", cfg_attr_allow, "WS-LINT-006"));

  let cfg_attr_deny_ok = r#"//! Good cfg_attr deny.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]
/// Fn.
pub fn f() {}
"#;
  assert!(!has_rule("crates/worksteal-runtime/src/cfg_attr_deny.rs", cfg_attr_deny_ok, "WS-LINT-006"));
}

#[test]
fn rev13_002_cfg_not_test_and_feature_test_helper_stay_in_prod_scope() {
  let not_test_mod = r#"//! Prod-only module.
#[cfg(not(test))]
mod prod_only {
  /// Bad float.
  pub struct Bad(f64);
}
"#;
  assert!(has_rule("crates/worksteal-domain/src/not_test_mod.rs", not_test_mod, "WS-LINT-004"));

  let feature_test_helper = r#"//! Feature module.
#[cfg(feature = "test_helper")]
mod helper {
  /// Bad float.
  pub struct Bad(f64);
}
"#;
  assert!(has_rule("crates/worksteal-domain/src/feature_helper.rs", feature_test_helper, "WS-LINT-004"));

  let cfg_all_test = r#"//! All test module.
#[cfg(all(unix, test))]
mod unix_tests {
  #[test]
  fn ok_in_test() {
    let _x: f64 = 1.5;
  }
}
"#;
  assert!(!has_rule("crates/worksteal-domain/src/all_test.rs", cfg_all_test, "WS-LINT-004"));
}

#[test]
fn rev13_003_detects_for_loop_string_literal_and_float_literal_in_domain() {
  let for_loop = r#"//! Bad for loop.
/// Sums elements.
pub fn sum(xs: &[u32]) -> u32 {
  let mut total = 0;
  for x in xs {
    total += *x;
  }
  total
}
"#;
  assert!(has_rule("crates/worksteal-domain/src/for_loop.rs", for_loop, "WS-LINT-009"));

  let str_lit = r#"//! Bad string literal.
/// Uses string literal without type annotation.
pub fn use_str() {
  let _s = "hello";
}
"#;
  assert!(has_rule("crates/worksteal-domain/src/str_lit.rs", str_lit, "WS-LINT-009"));

  let float_lit = r#"//! Bad float literal.
/// Uses float literal without type annotation.
pub fn use_float() {
  let _x = 1.5;
}
"#;
  assert!(has_rule("crates/worksteal-domain/src/float_lit.rs", float_lit, "WS-LINT-004"));
}

#[test]
fn rev13_004_lock_callback_detects_nested_if_and_local_init_callbacks() {
  let nested_if = r#"//! Nested if callback under lock.
/// Runs callback inside if while holding lock.
pub fn bad_nested<L, F>(lock: &L, cond: bool, callback: F) {
  let guard = lock.lock();
  if cond {
    callback();
  }
  drop(guard);
}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/nested_lock.rs", nested_if, "lock_callback"));

  let local_init_cb = r#"//! Local init callback under lock.
/// Runs callback inside let initializer while holding lock.
pub fn bad_local_init<L, F>(lock: &L, callback: F) {
  let guard = lock.lock();
  let _ = callback();
  drop(guard);
}
"#;
  assert!(has_rule("crates/worksteal-runtime/src/local_init_lock.rs", local_init_cb, "lock_callback"));

  let scoped_release_ok = r#"//! Scoped block releases lock before callback.
/// Acquires lock in inner block, drops on block exit, then invokes callback.
pub fn good_scoped<L, F>(lock: &L, callback: F) {
  {
    let _guard = lock.lock();
  }
  callback();
}
"#;
  assert!(!has_rule("crates/worksteal-runtime/src/scoped_lock.rs", scoped_release_ok, "lock_callback"));
}

#[test]
fn rev13_005_complexity_judge_reports_violation_when_threshold_exceeded() {
  let complex = r#"//! Overly complex function.
/// Exceeds cyclomatic and cognitive thresholds.
pub fn too_complex(x: u32) -> u32 {
  let mut acc = 0;
  if x > 1 {
    if x > 2 {
      if x > 3 {
        if x > 4 {
          if x > 5 {
            if x > 6 {
              acc += 1;
            }
          }
        }
      }
    }
  }
  acc
}
"#;
  assert!(has_rule("crates/worksteal-domain/src/too_complex.rs", complex, "complexity"));
}

const WS010: &str = "WS-LINT-010";

fn ws010_count(path: &str, src: &str) -> usize {
  let report = check_source(path, src);
  assert!(report.parse_failures.is_empty(), "unexpected parse failures: {:?}", report.parse_failures);
  report.violations.iter().filter(|v| v.rule == WS010).count()
}

/// `WS-LINT-010` の (a)〜(d) をすべて含む本体。許可パス・試験コードでは検出されないことの確認にも使う。
const WS010_BODY: &str = r#"use worksteal_domain::enqueue_task;
use worksteal_domain::{self as wd};
use worksteal_domain::*;
use crate::core_gateway::schedule_next;

fn calls(p: &mut RepoPool, state: &mut SchedulerState, s: SchedulerState) {
  worksteal_domain::schedule_next(&mut p);
  wd::steal_task(p);
  state.add_pool(pool);
  SchedulerState::register_worker(&mut s, r, w);
  let x: &mut Task = make();
  let built = RepoPool { repo_key, max_workers };
  let task = Task::new(key);
}
"#;

#[test]
fn ws_lint_010_a_detects_import_rename_glob_full_path_and_reexport_route() {
  let path = "crates/worksteal-runtime/src/foo.rs";
  assert_eq!(ws010_count(path, "//! M.\nuse worksteal_domain::enqueue_task;\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nuse worksteal_domain::{self as wd};\nfn f() { wd::steal_task(p); }\n"), 2);
  assert_eq!(ws010_count(path, "//! M.\nuse worksteal_domain::*;\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { worksteal_domain::schedule_next(&mut p); }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nuse crate::core_gateway::schedule_next;\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nuse worksteal_domain as wd;\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nuse worksteal_domain::steal_task as st;\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nextern crate worksteal_domain as wd;\n"), 1);
}

#[test]
fn ws_lint_010_b_detects_method_call_and_ufcs_in_cli() {
  let path = "crates/worksteal-cli/src/bar.rs";
  assert_eq!(ws010_count(path, "//! M.\nfn f() { state.add_pool(pool); }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { SchedulerState::register_worker(&mut s, r, w); }\n"), 1);
}

#[test]
fn ws_lint_010_c_detects_mut_reference_to_aggregate() {
  let path = "crates/worksteal-cli/src/bar.rs";
  assert_eq!(ws010_count(path, "//! M.\nfn f(p: &mut RepoPool) {}\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { let x: &mut Task = make(); }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nstruct S<'a> { lease: &'a mut worksteal_domain::Lease }\n"), 1);
}

#[test]
fn ws_lint_010_d_detects_struct_literal_and_constructor() {
  let path = "crates/worksteal-cli/src/bar.rs";
  assert_eq!(ws010_count(path, "//! M.\nfn f() { let p = RepoPool { repo_key, max_workers }; }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { let t = Task::new(key); }\n"), 1);
}

#[test]
fn ws_lint_010_ignores_shell_owned_same_names_and_generic_methods() {
  let src = r#"//! Shell helpers.
fn enqueue_task() {}

fn run(queue: &mut ShellQueue) {
  enqueue_task();
  queue.push_unique(key);
  queue.remove_key(key);
  queue.drain_all();
}
"#;
  assert_eq!(ws010_count("crates/worksteal-runtime/src/foo.rs", src), 0);
}

#[test]
fn ws_lint_010_allows_gateway_paths_but_rejects_leaks_from_them() {
  let body = format!("//! Gateway.\n{WS010_BODY}");
  assert_eq!(ws010_count("crates/worksteal-runtime/src/core_gateway.rs", &body), 0);
  assert_eq!(ws010_count("crates/worksteal-runtime/src/core_gateway/hydrate.rs", &body), 0);

  let leaks = "//! Gateway.\npub use worksteal_domain::schedule_next;\npub(crate) use worksteal_domain::add_pool;\npub type Pool = worksteal_domain::RepoPool;\n";
  assert_eq!(ws010_count("crates/worksteal-runtime/src/core_gateway.rs", leaks), 3);
  let glob_leak = "//! Gateway.\npub(crate) use worksteal_domain::*;\npub use worksteal_domain as wd;\n";
  assert_eq!(ws010_count("crates/worksteal-runtime/src/core_gateway/x.rs", glob_leak), 2);
  let private = "//! Gateway.\nuse worksteal_domain::schedule_next;\ntype Pool = worksteal_domain::RepoPool;\n";
  assert_eq!(ws010_count("crates/worksteal-runtime/src/core_gateway.rs", private), 0);
}

#[test]
fn ws_lint_010_skips_test_code_and_domain() {
  let in_cfg_test = format!("//! M.\n#[cfg(test)]\nmod tests {{\n{WS010_BODY}}}\n");
  assert_eq!(ws010_count("crates/worksteal-runtime/src/foo.rs", &in_cfg_test), 0);
  let body = format!("//! M.\n{WS010_BODY}");
  assert_eq!(ws010_count("crates/worksteal-runtime/tests/x.rs", &body), 0);
  assert_eq!(ws010_count("crates/worksteal-domain/src/x.rs", &body), 0);
  assert!(ws010_count("crates/worksteal-runtime/src/foo.rs", &body) >= 13);
}

/// REV27-002：許可パスの中から、`&mut` 集約や集約を含む別名が別の形で漏れる経路。
#[test]
fn ws_lint_010_a_prime_rejects_signature_field_and_nested_alias_leaks() {
  let leak = "crates/worksteal-runtime/src/core_gateway/leak.rs";
  assert_eq!(ws010_count(leak, "//! M.\npub type M<'a> = &'a mut worksteal_domain::RepoPool;\n"), 1);
  assert_eq!(ws010_count(leak, "//! M.\npub type V = Vec<worksteal_domain::RepoPool>;\n"), 1);
  let returns_mut =
    "//! M.\nimpl CoreGateway {\n  pub fn scheduler_mut(&mut self) -> &mut SchedulerState { &mut self.scheduler }\n}\n";
  assert_eq!(ws010_count("crates/worksteal-runtime/src/core_gateway.rs", returns_mut), 1);
  let wrapper = "//! M.\npub(crate) fn enq(p: &mut RepoPool) { worksteal_domain::enqueue_task(p) }\n";
  assert_eq!(ws010_count(leak, wrapper), 1);
  let field = "//! M.\npub struct Handle<'a> {\n  pub pool: Option<&'a mut RepoPool>,\n}\n";
  assert_eq!(ws010_count(leak, field), 1);
  let trait_impl =
    "//! M.\nimpl Source for CoreGateway {\n  fn pools(&mut self) -> &mut [RepoPool] { &mut self.pools }\n}\n";
  assert_eq!(ws010_count(leak, trait_impl), 1);

  // ゲートウェイ内に閉じた可視性（子ファイルの `pub(super)`・非公開）は漏出ではない。
  let internal = "//! M.\npub(super) fn apply(p: &mut RepoPool) {}\nfn helper(s: &mut SchedulerState) {}\npub struct Step {\n  pub(super) pools: Vec<RepoPool>,\n}\n";
  assert_eq!(ws010_count(leak, internal), 0);
  // ただし `core_gateway.rs` 自身の `pub(super)` はクレートの根へ届くので漏出である。
  assert_eq!(
    ws010_count("crates/worksteal-runtime/src/core_gateway.rs", "//! M.\npub(super) fn apply(p: &mut RepoPool) {}\n"),
    1
  );
}

/// REV27-003：改名・別名・ジェネリクス・qself による (b)(c)(d) の迂回。
#[test]
fn ws_lint_010_rejects_aggregate_renames_aliases_nested_mut_and_qself() {
  let path = "crates/worksteal-runtime/src/foo.rs";
  assert_eq!(ws010_count(path, "//! M.\nuse worksteal_domain::{RepoPool as P};\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nuse worksteal_domain::Task as T;\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\ntype Q = worksteal_domain::Task;\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\npub type Pools = Vec<RepoPool>;\n"), 1);
  let nested = "//! M.\nfn f(\n  a: &mut Vec<RepoPool>,\n  b: &mut [Task],\n  c: &mut Option<Task>,\n  d: &mut (RepoPool),\n) {}\n";
  assert_eq!(ws010_count(path, nested), 4);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { <worksteal_domain::SchedulerState>::add_pool(&s, p); }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { let p = <RepoPool>::new(k, m); }\n"), 1);
  // 集約を読むだけの別名・所有・不変参照は対象外。
  assert_eq!(
    ws010_count(path, "//! M.\nuse worksteal_domain::RepoPool;\nfn f(p: &RepoPool, v: Vec<RepoPool>) {}\n"),
    0
  );
}

/// REV27-010：許可パスは区切り付きの前方一致で判定し、`#[path]` での持ち込みも拒否する。
#[test]
fn ws_lint_010_allowed_path_is_prefix_matched_and_path_attribute_is_rejected() {
  let body = format!("//! M.\n{WS010_BODY}");
  assert!(ws010_count("crates/worksteal-cli/src/x/worksteal-runtime/src/core_gateway/a.rs", &body) >= 13);
  assert!(ws010_count("crates/worksteal-runtime/src/core_gateway_extra.rs", &body) >= 13);
  assert_eq!(ws010_count("./crates/worksteal-runtime/src/core_gateway/hydrate.rs", &body), 0);
  let smuggle = "//! Lib.\n#[path = \"core_gateway/evil.rs\"]\nmod evil;\n";
  assert_eq!(ws010_count("crates/worksteal-runtime/src/lib.rs", smuggle), 1);
  assert_eq!(ws010_count("crates/worksteal-runtime/src/core_gateway.rs", smuggle), 0);
}

/// REV27-011：式マクロの本体も検査する。
#[test]
fn ws_lint_010_inspects_expression_macro_bodies() {
  let path = "crates/worksteal-runtime/src/foo.rs";
  assert_eq!(ws010_count(path, "//! M.\nfn f() { println!(\"{:?}\", worksteal_domain::enqueue_task(p, 1)); }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { let v = vec![worksteal_domain::steal_task(p)]; }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { assert_eq!(state.add_pool(pool), Ok(())); }\n"), 1);
  assert_eq!(ws010_count(path, "//! M.\nfn f() { let s = format!(\"{}\", Task::new(k).key); }\n"), 1);
}

/// RR27-001：クロージャ・トレイトオブジェクトの境界、ジェネリクス、`pub(in …)`、所有フィールド、`Deref` による漏出。
#[test]
fn ws_lint_010_a_prime_rejects_closure_bounds_restricted_paths_owned_fields_and_deref() {
  let leak = "crates/worksteal-runtime/src/core_gateway/leak.rs";
  let cases = [
    "pub fn with_pool(f: impl FnOnce(&mut RepoPool)) {}",
    "pub fn with_pool<F: FnOnce(&mut RepoPool)>(f: F) {}",
    "pub fn with_pool<F>(f: F) where F: FnOnce(&mut RepoPool) {}",
    "pub fn with_pool(f: &mut dyn FnMut(&mut RepoPool)) {}",
    "pub fn hook() -> Box<dyn FnMut(&mut RepoPool)> { todo() }",
    "pub fn pool() -> impl DerefMut<Target = &'static mut RepoPool> { todo() }",
    "pub fn pool() -> impl DerefMut<Target = RepoPool> { todo() }",
    "pub fn tasks() -> Box<dyn AsMut<Vec<Task>>> { todo() }",
    "pub(in super::super) fn apply(p: &mut RepoPool) {}",
    "pub struct Gateway {\n  pub(crate) scheduler: SchedulerState,\n}",
    "pub enum Leak {\n  Pool(RepoPool),\n}",
    "impl Deref for CoreGateway {\n  type Target = SchedulerState;\n  fn deref(&self) -> &SchedulerState { &self.scheduler }\n}",
    "impl DerefMut for Handle {\n  type Target = Vec<RepoPool>;\n}",
  ];
  for case in cases {
    assert!(ws010_count(leak, &format!("//! M.\n{case}\n")) >= 1, "not detected: {case}");
  }
  // 内部に閉じたもの（非公開フィールド・非公開列挙・子ファイルの `pub(super)`）は対象外。
  let internal = "//! M.\npub struct Gateway {\n  scheduler: SchedulerState,\n}\nenum Inner {\n  Pool(RepoPool),\n}\npub(super) fn run(f: impl FnOnce(&mut RepoPool)) {}\npub fn view() -> impl Deref<Target = RepoPool> { todo() }\n";
  assert_eq!(ws010_count(leak, internal), 0);
}

/// RR27-002：`cfg_attr` の中の `path = …` でも許可パスのファイルを持ち込めない。
#[test]
fn ws_lint_010_rejects_path_attribute_nested_in_cfg_attr() {
  let smuggle = "//! Lib.\n#[cfg_attr(unix, path = \"core_gateway/evil.rs\")]\nmod evil;\n";
  assert_eq!(ws010_count("crates/worksteal-runtime/src/lib.rs", smuggle), 1);
  let nested = "//! Lib.\n#[cfg_attr(unix, cfg_attr(test, path = \"core_gateway/evil.rs\"))]\nmod evil;\n";
  assert_eq!(ws010_count("crates/worksteal-runtime/src/lib.rs", nested), 1);
}

/// PR #35（CodeRabbit）：関数ポインタの引数・戻り値に隠れた `&mut` 集約も漏出として拒否する。
#[test]
fn ws_lint_010_a_prime_rejects_function_pointers_handing_out_mut_aggregates() {
  let leak = "crates/worksteal-runtime/src/core_gateway/leak.rs";
  let cases = [
    "pub fn with_scheduler(f: fn(&mut SchedulerState)) {}",
    "pub fn hook() -> fn() -> &'static mut RepoPool { todo() }",
    "pub fn hooks(f: Vec<fn(&mut Task) -> u32>) {}",
  ];
  for case in cases {
    assert_eq!(ws010_count(leak, &format!("//! M.\n{case}\n")), 1, "not detected: {case}");
  }
  let read_only = "//! M.\npub fn view(f: fn(&SchedulerState) -> u32) {}\nfn private(f: fn(&mut SchedulerState)) {}\n";
  assert_eq!(ws010_count(leak, read_only), 0);
}

/// PR #35（CodeRabbit）：`#[cfg(test)]` の付いた項目は、モジュールでなくても試験コードとして扱う。
#[test]
fn ws_lint_010_skips_items_and_impl_items_under_cfg_test() {
  let path = "crates/worksteal-runtime/src/foo.rs";
  let test_only = "//! M.\n#[cfg(test)]\nfn helper(p: &mut RepoPool) { worksteal_domain::schedule_next(p); }\n#[cfg(test)]\nuse worksteal_domain::enqueue_task;\nimpl Shell {\n  #[cfg(test)]\n  fn helper(p: &mut RepoPool) {}\n}\n";
  assert_eq!(ws010_count(path, test_only), 0);
  let prod = "//! M.\n#[cfg(any(test, unix))]\nfn a(p: &mut RepoPool) {}\n#[cfg(not(test))]\nfn b(p: &mut RepoPool) {}\nimpl Shell {\n  #[cfg(any(test, unix))]\n  fn c(p: &mut RepoPool) {}\n}\n";
  assert_eq!(ws010_count(path, prod), 3);
  let gateway = "crates/worksteal-runtime/src/core_gateway.rs";
  let test_leak = "//! M.\nimpl CoreGateway {\n  #[cfg(test)]\n  pub fn raw(&mut self) -> &mut SchedulerState { &mut self.scheduler }\n}\n";
  assert_eq!(ws010_count(gateway, test_leak), 0);
}

/// PR #35（CodeRabbit）：許可パスの中の非公開の別名（`use … as`・`type`）を経由した再公開・`&mut` の受け渡しを拒否する。
#[test]
fn ws_lint_010_a_prime_resolves_local_aliases_of_transitions_and_aggregates() {
  let gateway = "crates/worksteal-runtime/src/core_gateway.rs";
  let cases = [
    "use worksteal_domain::enqueue_task as enq;\npub use self::enq as submit;",
    "pub use self::enq as submit;\nuse worksteal_domain::enqueue_task as enq;",
    "use worksteal_domain::enqueue_task as enq;\nuse self::enq as e2;\npub(crate) use self::e2;",
    "type S = SchedulerState;\nimpl CoreGateway {\n  pub fn raw(&mut self) -> &mut S { &mut self.scheduler }\n}",
    "impl CoreGateway {\n  pub fn raw(&mut self) -> &mut S { &mut self.scheduler }\n}\ntype S = SchedulerState;",
    "type A = SchedulerState;\ntype B = A;\npub fn raw(g: &mut CoreGateway) -> &mut B { todo() }",
    "use worksteal_domain::SchedulerState as S;\npub fn raw(g: &mut CoreGateway) -> &mut S { todo() }",
    "type M<'a> = &'a mut RepoPool;\npub fn pool(&mut self) -> M<'_> { todo() }",
    "type F = fn(&mut SchedulerState);\npub fn run(f: F) {}",
    "type S = SchedulerState;\npub type Exposed = S;",
    "type S = SchedulerState;\npub struct Handle {\n  pub inner: S,\n}",
  ];
  for case in cases {
    assert!(ws010_count(gateway, &format!("//! M.\n{case}\n")) >= 1, "not detected: {case}");
  }
  let internal = "//! M.\nuse worksteal_domain::enqueue_task as enq;\ntype S = SchedulerState;\ntype M<'a> = &'a mut RepoPool;\nfn apply(s: &mut S, p: M<'_>) { enq(p); }\npub fn view(&self) -> &S { &self.scheduler }\npub use self::other as submit;\n";
  assert_eq!(ws010_count(gateway, internal), 0);
}

/// PR #35（CodeRabbit）：CLI に絶対パスを渡しても、リポジトリ相対の形で許可パスを判定する。似た名前の別ディレクトリは
/// 引き続き許可しない。
#[test]
fn ws_lint_010_classifies_absolute_paths_relative_to_the_root() {
  let root = std::env::temp_dir().join(format!("syn-check-abs-{}", std::process::id()));
  let gateway = root.join("crates/worksteal-runtime/src/core_gateway.rs");
  let look_alike = root.join("crates/worksteal-cli/src/x/worksteal-runtime/src/core_gateway.rs");
  let body = "//! Gateway.\nuse worksteal_domain::enqueue_task;\nfn f(p: &mut RepoPool) { enqueue_task(p); }\n";
  for file in [&gateway, &look_alike] {
    std::fs::create_dir_all(file.parent().expect("parent")).expect("create dirs");
    std::fs::write(file, body).expect("write source");
  }
  let count = |root: &std::path::Path, file: &std::path::PathBuf| {
    let report = syn_check::check_paths_from(root, std::slice::from_ref(file));
    report.violations.iter().filter(|v| v.rule == WS010).count()
  };
  assert!(gateway.is_absolute());
  assert_eq!(count(&root, &gateway), 0);
  assert!(count(&root, &look_alike) >= 2);
  // 根の外にある（相対化できない）パスは許可しない。
  assert!(count(&root.join("elsewhere"), &gateway) >= 2);
  std::fs::remove_dir_all(&root).expect("cleanup");
}
