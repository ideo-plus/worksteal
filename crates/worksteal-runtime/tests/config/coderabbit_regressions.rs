//! PR #33 の CodeRabbit 指摘（全 8 スレッドと設計注記 1 件）の回帰テスト。

use worksteal_runtime::{ConfigErrorCode as Code, ReloadPlan};

use crate::fixtures::{ConfigDoc, load, rejected};

#[test]
fn messages_never_echo_the_rejected_value() {
  let cases = [
    ConfigDoc::valid(1).top("daemon.dry_run", "maybe7341"),
    ConfigDoc::valid(1).top("webhook.port", "port7341x"),
    ConfigDoc::valid(1).top("webhook.port", "99997341"),
    ConfigDoc::valid(1).top("daemon.log_level", "level7341"),
    ConfigDoc::valid(1).top("global_limits.max_kern_num_files_ratio", "0.7341"),
  ];
  for doc in cases {
    let report = rejected(&doc.render());
    assert!(!format!("{report}").contains("7341"), "Display echoes the value: {report}");
    assert!(!format!("{report:?}").contains("7341"), "Debug echoes the value");
  }
}

#[test]
fn polling_pairs_are_checked_even_when_another_timing_field_fails() {
  let yaml = ConfigDoc::valid(1).top("polling.backoff_initial_sec", "0").top("polling.timeout_sec", "90").render();
  let report = rejected(&yaml);
  assert!(report.contains(Code::OutOfRange, "polling.backoff_initial_sec"), "{report}");
  assert!(report.contains(Code::Inconsistent, "polling.timeout_sec"), "{report}");
}

#[test]
fn empty_forbidden_pattern_is_an_invalid_glob() {
  let report = rejected(&ConfigDoc::valid(1).repo(0, "forbidden_models", "[\"\"]").render());
  assert!(report.contains(Code::InvalidGlob, "repositories[0].forbidden_models[0]"), "{report}");
  let report = rejected(&ConfigDoc::valid(1).repo(0, "allowed_agents", "[\"\"]").render());
  assert!(report.contains(Code::InvalidFormat, "repositories[0].allowed_agents[0]"), "{report}");
}

#[test]
fn valid_globs_still_screen_models_when_a_sibling_glob_is_invalid() {
  let yaml = ConfigDoc::valid(1)
    .repo(0, "forbidden_models", "[\"[abc\", \"*high*\"]")
    .repo(0, "allowed_models", "[gemini-4-neon-high]")
    .render();
  let report = rejected(&yaml);
  assert!(report.contains(Code::InvalidGlob, "repositories[0].forbidden_models[0]"), "{report}");
  assert!(report.contains(Code::ForbiddenModel, "repositories[0].allowed_models[0]"), "{report}");
}

#[test]
fn backoff_order_is_checked_even_when_max_attempts_is_invalid() {
  let yaml = ConfigDoc::valid(1).repo(0, "retry.max_attempts", "0").repo(0, "retry.backoff_secs", "[30, 10]").render();
  let report = rejected(&yaml);
  assert!(report.contains(Code::OutOfRange, "repositories[0].retry.max_attempts"), "{report}");
  assert!(report.contains(Code::Inconsistent, "repositories[0].retry.backoff_secs[1]"), "{report}");
}

#[test]
fn duplicates_are_reported_even_when_the_repository_has_other_violations() {
  let yaml = ConfigDoc::valid(2).repo(1, "repo", "owner0/repo0").repo(1, "max_workers", "0").render();
  let report = rejected(&yaml);
  assert!(report.contains(Code::DuplicateRepo, "repositories[1].repo"), "{report}");
  assert!(report.contains(Code::OutOfRange, "repositories[1].max_workers"), "{report}");
}

#[test]
fn parent_references_above_the_root_are_dropped_for_uniqueness() {
  let yaml = ConfigDoc::valid(2).repo(1, "local_clone_path", "/../srv/repos/repo0").render();
  let report = rejected(&yaml);
  assert!(report.contains(Code::DuplicateClonePath, "repositories[1].local_clone_path"), "{report}");
}

#[test]
fn port_conflict_is_reported_even_when_the_sections_have_other_violations() {
  let yaml = ConfigDoc::valid(1)
    .top("webhook.max_body_bytes", "1")
    .top("webhook.port", "20000")
    .top("metrics.port", "20000")
    .top("metrics.path", "no-slash")
    .render();
  let report = rejected(&yaml);
  assert!(report.contains(Code::PortConflict, "metrics.port"), "{report}");
  assert!(report.contains(Code::OutOfRange, "webhook.max_body_bytes"), "{report}");
  assert!(report.contains(Code::InvalidFormat, "metrics.path"), "{report}");
}

#[test]
fn reload_treats_parent_references_in_clone_paths_conservatively() {
  let current = load(&ConfigDoc::valid(1).repo(0, "local_clone_path", "/srv/p").render()).expect("current");
  let via_link = load(&ConfigDoc::valid(1).repo(0, "local_clone_path", "/srv/link/../p").render()).expect("next");
  let plan = ReloadPlan::between(&current, &via_link);
  assert_eq!(plan.restart_required()[0].as_str(), "repositories[0].local_clone_path");
  assert_ne!(current.config_hash(), via_link.config_hash());
  let tidy = load(&ConfigDoc::valid(1).repo(0, "local_clone_path", "/srv//./p/").render()).expect("tidy");
  assert!(ReloadPlan::between(&current, &tidy).restart_required().is_empty());
}
