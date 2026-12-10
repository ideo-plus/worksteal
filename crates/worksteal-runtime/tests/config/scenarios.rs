//! 設計書サンプル（§5.1・§5.2）と SC-022〜025・SC-036 の受け入れテスト。

use worksteal_domain::WorktreePolicy;
use worksteal_runtime::{
  ActiveConfig, ConfigErrorCode as Code, ConfigReport, DaemonMode, EscalationChannel, LogLevel, PollingAuthSource,
  ReloadPlan,
};

use crate::fixtures::{ConfigDoc, FakeEnv, assert_rejects, load, rejected, schema_sample};

#[test]
fn sample_5_1_full_config_passes_as_written() {
  let config = load(&schema_sample("### 5.1")).expect("§5.1 must validate");
  assert_eq!(config.global_limits().max_kern_num_files_ratio.get(), 500);
  assert_eq!(config.repositories().len(), 2);
  let fraktor = &config.repositories()[1];
  assert_eq!(fraktor.repo, "j5ik2o/fraktor-rs");
  assert_eq!(fraktor.max_workers.get(), 3);
  assert_eq!(fraktor.worktree.child_worktree_prefix, "frk-steal");
  assert_eq!(fraktor.escalation.channel, EscalationChannel::OrcaMail);
  assert_eq!(config.config_hash().to_hex().len(), 64);
}

#[test]
fn sample_5_2_minimal_config_passes_and_applies_defaults() {
  let config = load(&schema_sample("### 5.2")).expect("§5.2 must validate");
  assert_eq!(config.daemon().mode, DaemonMode::Launchd);
  assert_eq!(config.daemon().log_level, LogLevel::Info);
  assert_eq!(config.daemon().tick_interval_sec.get(), 10);
  assert_eq!(config.webhook().port, 18_765);
  assert_eq!(config.metrics().port, 19_108);
  assert_eq!(config.polling().auth, PollingAuthSource::GhCli);
  assert_eq!(config.orca().start_gate_command, None);
  let repo = &config.repositories()[0];
  assert_eq!(repo.retry.limit().get(), 3);
  assert_eq!(repo.heartbeat.inactivity_timeout_sec.get(), 900);
  assert_eq!(repo.worktree.unpushed_diff_policy, WorktreePolicy::HandoverOrEscalate);
  assert_eq!(repo.escalation.target_bot, "worksteal-lieutenant");
  assert!(repo.forbidden_models.is_empty());
}

#[test]
fn sc_022_valid_config_starts() {
  let yaml = ConfigDoc::valid(2).top("orca.start_gate_command", "/usr/local/bin/claude-start-gate").render();
  let config = load(&yaml).expect("SC-022 config must validate");
  assert_eq!(config.orca().start_gate_command.as_deref(), Some("/usr/local/bin/claude-start-gate"));
}

fn assert_fail_first(yaml: &str, code: Code, path: &str) {
  let dir = tempfile::tempdir().expect("tempdir");
  let db = dir.path().join("state.sqlite3");
  let yaml = yaml.replace("/var/lib/worksteal/state.sqlite3", &db.display().to_string());
  assert_rejects(&yaml, code, path);
  assert_eq!(ConfigReport::EXIT_CODE, 2);
  assert!(!db.exists(), "validation must not create the SQLite file");
}

#[test]
fn sc_023_missing_schema_version() {
  let mut doc = ConfigDoc::valid(1);
  doc.top = doc.top.remove("schema_version");
  assert_fail_first(&doc.render(), Code::MissingField, "schema_version");
}

#[test]
fn sc_023_max_workers_string() {
  let yaml = ConfigDoc::valid(1).repo(0, "max_workers", "\"two\"").render();
  assert_fail_first(&yaml, Code::TypeMismatch, "repositories[0].max_workers");
}

#[test]
fn sc_023_max_workers_zero() {
  let yaml = ConfigDoc::valid(1).repo(0, "max_workers", "0").render();
  assert_fail_first(&yaml, Code::OutOfRange, "repositories[0].max_workers");
}

#[test]
fn sc_023_kern_num_files_ratio_1_2() {
  let yaml = ConfigDoc::valid(1).top("global_limits.max_kern_num_files_ratio", "1.2").render();
  assert_fail_first(&yaml, Code::OutOfRange, "global_limits.max_kern_num_files_ratio");
}

#[test]
fn sc_023_duplicate_owner_repo() {
  let yaml = ConfigDoc::valid(2).repo(1, "repo", "owner0/repo0").render();
  assert_fail_first(&yaml, Code::DuplicateRepo, "repositories[1].repo");
}

#[test]
fn sc_023_unknown_key() {
  let yaml = ConfigDoc::valid(1).repo(0, "heartbeat.unknown_knob", "1").render();
  assert_fail_first(&yaml, Code::UnknownField, "repositories[0].heartbeat.unknown_knob");
}

#[test]
fn sc_024_forbidden_model_patterns() {
  for model in ["gemini-4-neon-high", "gemini-4-neon-xhigh", "claude-opus-4-6-xhigh"] {
    let yaml = ConfigDoc::valid(1).repo(0, "allowed_models", &format!("[gemini-4-neon-medium, {model}]")).render();
    assert_fail_first(&yaml, Code::ForbiddenModel, "repositories[0].allowed_models[1]");
  }
}

#[test]
fn all_violations_are_collected_in_one_report() {
  let yaml = ConfigDoc::valid(2)
    .top("daemon.surprise", "1")
    .top("polling.timeout_sec", "90")
    .repo(0, "max_workers", "0")
    .repo(1, "allowed_models", "[gpt-xhigh]")
    .render();
  let report = rejected(&yaml);
  assert!(report.contains(Code::UnknownField, "daemon.surprise"));
  assert!(report.contains(Code::Inconsistent, "polling.timeout_sec"));
  assert!(report.contains(Code::OutOfRange, "repositories[0].max_workers"));
  assert!(report.contains(Code::ForbiddenModel, "repositories[1].allowed_models[0]"));
  assert_eq!(report.violations().len(), 4, "{report}");
}

fn active(doc: &ConfigDoc) -> ActiveConfig {
  ActiveConfig::new(load(&doc.render()).expect("initial config"))
}

#[test]
fn sc_025_failed_reload_keeps_current_config() {
  let mut current = active(&ConfigDoc::valid(1));
  let before = current.clone();
  let invalid = ConfigDoc::valid(1).top("schema_version", "2").repo(0, "max_workers", "5").render();
  let report = current.try_reload(invalid.as_bytes(), &FakeEnv::standard(), |_| 0).expect_err("reload must fail");
  assert!(report.contains(Code::OutOfRange, "schema_version"));
  assert_eq!(current, before);
  assert_eq!(current.current().repositories()[0].max_workers.get(), 2);
}

#[test]
fn sc_036_shrink_below_busy_is_rejected_and_planned() {
  let base = ConfigDoc::valid(2).repo(1, "repo", "j5ik2o/fraktor-rs").repo(1, "max_workers", "3");
  let mut current = active(&base);
  let before = current.clone();
  let shrunk = base.clone().repo(1, "max_workers", "2");
  let next = load(&shrunk.render()).expect("shrunk config validates on its own");
  let plan = ReloadPlan::between(current.current(), &next);
  let change = &plan.max_workers_changes()[0];
  assert_eq!((change.repo.as_str(), change.current.get(), change.requested.get()), ("j5ik2o/fraktor-rs", 3, 2));
  assert!(change.is_shrink());
  let busy = |repo: &str| if repo == "j5ik2o/fraktor-rs" { 3 } else { 0 };
  let report = current.try_reload(shrunk.render().as_bytes(), &FakeEnv::standard(), busy).expect_err("must reject");
  assert!(report.contains(Code::ShrinkBelowBusy, "repositories[1].max_workers"), "{report}");
  assert_eq!(current, before);
  let plan = current.try_reload(shrunk.render().as_bytes(), &FakeEnv::standard(), |_| 2).expect("2 busy fits");
  assert_eq!(plan.hot_reload()[0].as_str(), "repositories[1].max_workers");
  assert_eq!(current.current().repositories()[1].max_workers.get(), 2);
}

#[test]
fn reload_plan_classifies_restart_hot_added_and_removed() {
  let current = load(&ConfigDoc::valid(2).render()).expect("current");
  let mut next_doc = ConfigDoc::valid(3).top("webhook.port", "18766").top("daemon.log_level", "debug");
  next_doc.repos.remove(0);
  let next_doc = next_doc.repo(0, "local_clone_path", "/srv/elsewhere").repo(0, "heartbeat.grace_period_sec", "60");
  let next = load(&next_doc.render()).expect("next");
  let plan = ReloadPlan::between(&current, &next);
  let paths = |list: &[worksteal_runtime::FieldPath]| list.iter().map(|p| p.as_str().to_string()).collect::<Vec<_>>();
  assert_eq!(paths(plan.restart_required()), ["webhook.port", "repositories[0].local_clone_path"]);
  assert_eq!(paths(plan.hot_reload()), ["daemon.log_level", "repositories[0].heartbeat.grace_period_sec"]);
  assert_eq!(plan.added_repositories(), ["owner2/repo2"]);
  assert_eq!(plan.removed_repositories(), ["owner0/repo0"]);
  let violations = plan.violations(|repo| u16::from(repo == "owner0/repo0"));
  let codes: Vec<Code> = violations.iter().map(|v| v.code()).collect();
  assert_eq!(codes, [Code::RestartRequired, Code::RestartRequired, Code::RepoRemovalBusy]);
}

#[test]
fn duplicate_keys_and_tags_are_rejected_by_the_prescan() {
  let yaml = ConfigDoc::valid(1).render().replace("  max_workers: 2\n", "  max_workers: 2\n    max_workers: 64\n");
  let report = rejected(&yaml);
  assert!(report.contains(Code::DuplicateKey, "repositories[0].max_workers"), "{report}");
  assert_eq!(report.violations().len(), 1, "{report}");
  let tagged = ConfigDoc::valid(1).repo(0, "max_workers", "!!int 2").render();
  assert_rejects(&tagged, Code::TagForbidden, "repositories[0].max_workers");
}
