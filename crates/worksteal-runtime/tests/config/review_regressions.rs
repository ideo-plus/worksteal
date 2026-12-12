//! 独立レビュー指摘 REV28-001〜009 の回帰テスト。

use std::time::{Duration, Instant};

use worksteal_runtime::{ConfigErrorCode as Code, ReloadPlan};

use crate::fixtures::{ConfigDoc, assert_rejects, load, rejected};

const PLAIN_NUMBERS: &[&str] = &["-5", "1e3", ".inf", "0x1F", "0o17", "1.2345", "99999999999999999999"];

#[test]
fn rev28_001_plain_numbers_are_rejected_in_string_fields_and_string_lists() {
  for number in PLAIN_NUMBERS {
    let yaml = ConfigDoc::valid(1).repo(0, "lieutenant_bot", number).render();
    assert_rejects(&yaml, Code::TypeMismatch, "repositories[0].lieutenant_bot");
    let yaml = ConfigDoc::valid(1).repo(0, "allowed_agents", &format!("[{number}]")).render();
    assert_rejects(&yaml, Code::TypeMismatch, "repositories[0].allowed_agents[0]");
    // 宛先名の規則（SC-018）は既定の `target_bot` にも及ぶので、型の判定だけを見るために宛先を明示する。
    let quoted = ConfigDoc::valid(1)
      .repo(0, "lieutenant_bot", &format!("\"{number}\""))
      .repo(0, "escalation.target_bot", "worksteal-lieutenant")
      .render();
    assert!(load(&quoted).is_ok(), "quoted `{number}` is a string");
  }
}

#[test]
fn rev28_002_model_lists_are_bounded() {
  let many = format!("[{}]", (0..65).map(|i| format!("m{i}")).collect::<Vec<_>>().join(", "));
  assert_rejects(
    &ConfigDoc::valid(1).repo(0, "allowed_models", &many).render(),
    Code::OutOfRange,
    "repositories[0].allowed_models",
  );
  let many_globs = format!("[{}]", (0..65).map(|i| format!("\"*p{i}*\"")).collect::<Vec<_>>().join(", "));
  let yaml = ConfigDoc::valid(1).repo(0, "forbidden_models", &many_globs).render();
  assert_rejects(&yaml, Code::OutOfRange, "repositories[0].forbidden_models");
  let long = "m".repeat(257);
  let yaml = ConfigDoc::valid(1).repo(0, "allowed_models", &format!("[ok, {long}]")).render();
  assert_rejects(&yaml, Code::OutOfRange, "repositories[0].allowed_models[1]");
  let yaml = ConfigDoc::valid(1).repo(0, "forbidden_models", &format!("[\"*{long}\"]")).render();
  assert_rejects(&yaml, Code::OutOfRange, "repositories[0].forbidden_models[0]");
}

#[test]
fn rev28_002_worst_case_glob_matching_within_bounds_is_fast() {
  let pattern = format!("\"*{}b\"", "a".repeat(254));
  let models: Vec<String> = (0..64).map(|i| format!("{}{i:02}", "a".repeat(254))).collect();
  let yaml = ConfigDoc::valid(1)
    .repo(0, "forbidden_models", &format!("[{}]", vec![pattern; 64].join(", ")))
    .repo(0, "allowed_models", &format!("[{}]", models.join(", ")))
    .render();
  let started = Instant::now();
  assert!(load(&yaml).is_ok());
  let elapsed = started.elapsed();
  assert!(elapsed < Duration::from_secs(10), "64 x 64 worst-case globs took {elapsed:?}");
  // 上限値そのものは rev28_002_model_lists_are_bounded が固定する。ここでは揺れに強い緩い壁時計検査を 1 本だけ置く。
}

#[test]
fn rev28_004_equivalent_lexemes_share_hash_and_do_not_require_restart() {
  let base = ConfigDoc::valid(1).repo(0, "local_clone_path", "/srv/p").top("webhook.bind_addr", "\"::1\"");
  let variant = base.clone().repo(0, "local_clone_path", "/srv//p/").top("webhook.bind_addr", "\"0:0:0:0:0:0:0:1\"");
  let (a, b) = (load(&base.render()).expect("base"), load(&variant.render()).expect("variant"));
  assert_eq!(a.config_hash(), b.config_hash());
  assert!(ReloadPlan::between(&a, &b).restart_required().is_empty());
  assert_eq!(b.repositories()[0].local_clone_path, "/srv//p/");
}

#[test]
fn rev28_005_plain_number_secrets_never_appear_in_reports() {
  let cases = [
    ConfigDoc::valid(1).top("webhook.secret_env", "123456789").render(),
    ConfigDoc::valid(1).top("polling.auth_source", "token_env").top("polling.token_env", "0.123").render(),
  ];
  for (yaml, secret) in cases.iter().zip(["123456789", "0.123"]) {
    let report = rejected(yaml);
    assert!(report.has_code(Code::TypeMismatch), "{report}");
    assert!(!format!("{report}").contains(secret), "Display leaks the value: {report}");
    assert!(!format!("{report:?}").contains(secret), "Debug leaks the value");
  }
}

#[test]
fn rev28_006_non_mapping_sections_and_null_elements_report_only_the_type_mismatch() {
  for (raw, path) in [("[foo]", "repositories[0]"), ("[~]", "repositories[0]")] {
    let mut doc = ConfigDoc::valid(0);
    doc.repos.clear();
    let yaml = doc.render().replace("repositories:\n", &format!("repositories: {raw}\n"));
    let report = rejected(&yaml);
    assert!(report.contains(Code::TypeMismatch, path), "{report}");
    assert_eq!(report.violations().len(), 1, "{report}");
  }
  let mut doc = ConfigDoc::valid(1);
  doc.top = doc.top.remove("daemon.work_dir").set("daemon", "5");
  let report = rejected(&doc.render());
  assert!(report.contains(Code::TypeMismatch, "daemon"), "{report}");
  assert_eq!(report.violations().len(), 1, "{report}");
}

#[test]
fn rev28_008_ratio_lexemes_are_classified_by_core_schema() {
  let path = "global_limits.max_kern_num_files_ratio";
  assert_rejects(&ConfigDoc::valid(1).top(path, "0.5e").render(), Code::TypeMismatch, path);
  assert_rejects(&ConfigDoc::valid(1).top(path, "0.5000").render(), Code::InvalidFormat, path);
  assert_rejects(&ConfigDoc::valid(1).top(path, "5e-1").render(), Code::InvalidFormat, path);
}

#[test]
fn rr28_001_clone_paths_keep_their_lexeme_and_reject_empty_normal_forms() {
  for empty in [".", "./", "a/.."] {
    let yaml = ConfigDoc::valid(1).repo(0, "local_clone_path", &format!("\"{empty}\"")).render();
    assert_rejects(&yaml, Code::InvalidFormat, "repositories[0].local_clone_path");
  }
  let config = load(&ConfigDoc::valid(1).repo(0, "local_clone_path", "/srv/link/../p").render()).expect("valid path");
  assert_eq!(config.repositories()[0].local_clone_path, "/srv/link/../p");
}

#[test]
fn rr28_004_plain_numbers_and_booleans_in_enum_fields_are_type_mismatches() {
  for (path, raw) in
    [("daemon.log_level", "5"), ("daemon.log_level", "true"), ("polling.auth_source", "0x1F"), ("daemon.mode", "~")]
  {
    assert_rejects(&ConfigDoc::valid(1).top(path, raw).render(), Code::TypeMismatch, path);
  }
  let yaml = ConfigDoc::valid(1).repo(0, "escalation.channel", "false").render();
  assert_rejects(&yaml, Code::TypeMismatch, "repositories[0].escalation.channel");
  assert_rejects(
    &ConfigDoc::valid(1).top("daemon.log_level", "verbose").render(),
    Code::InvalidEnum,
    "daemon.log_level",
  );
}
