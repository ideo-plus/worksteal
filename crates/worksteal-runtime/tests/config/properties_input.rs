//! config-schema §4 PBT クラス 1〜5（構文破損・アンカー爆弾・未知キー・型不一致・範囲外）。

use proptest::prelude::*;
use worksteal_runtime::ConfigErrorCode as Code;

use crate::fixtures::{ConfigDoc, FakeEnv, assert_rejects, load, pbt, rejected, schema_sample};

const BROKEN_TAILS: &[&str] = &[
  "broken: \"unterminated\n",
  "broken: 'unterminated\n",
  "broken: [1, 2\n",
  "broken: {a: 1\n",
  "broken: a: b\n",
  "  - stray\n bad: 1\n",
];

/// `(パス, 最小値, 最大値)`。ルート節とリポジトリ内の整数フィールド。
const INT_FIELDS: &[(&str, u64, u64)] = &[
  ("daemon.tick_interval_sec", 1, 300),
  ("global_limits.max_concurrent_lean_builds", 1, 16),
  ("global_limits.heavy_queue.status_timeout_sec", 1, 60),
  ("storage.busy_timeout_ms", 100, 60_000),
  ("storage.retention_days", 1, 365),
  ("storage.webhook_dedup_ttl_sec", 300, 2_592_000),
  ("webhook.port", 1024, 65_535),
  ("webhook.max_body_bytes", 1024, 10_485_760),
  ("polling.backoff_initial_sec", 1, 600),
  ("metrics.port", 1024, 65_535),
];
const REPO_INT_FIELDS: &[(&str, u64, u64)] = &[
  ("max_workers", 1, 64),
  ("heartbeat.inactivity_timeout_sec", 60, 7200),
  ("heartbeat.grace_period_sec", 0, 1800),
  ("retry.max_attempts", 1, 10),
  ("stale_pr_threshold_sec", 300, 86_400),
  ("issue_close_verify_grace_sec", 0, 3600),
];
const BOOL_FIELDS: &[&str] =
  &["daemon.dry_run", "webhook.enabled", "metrics.enabled", "global_limits.heavy_queue.enabled"];
const SECTIONS: &[&str] = &[
  "",
  "daemon.",
  "global_limits.",
  "global_limits.heavy_queue.",
  "storage.",
  "webhook.",
  "polling.",
  "metrics.",
  "orca.",
];
const REPO_SECTIONS: &[&str] = &["", "heartbeat.", "retry.", "worktree.", "priority.", "escalation."];

const STRING_FIELDS: &[&str] =
  &["daemon.work_dir", "storage.sqlite_path", "webhook.orca_forward_source", "metrics.path", "orca.start_gate_command"];
const REPO_STRING_FIELDS: &[&str] =
  &["lieutenant_bot", "orca_repo_id", "local_clone_path", "worktree.child_worktree_prefix", "escalation.target_bot"];
const REPO_STRING_LISTS: &[&str] = &["allowed_agents", "allowed_models", "priority.bug_first_labels"];

/// YAML 1.2 コアスキーマで int または float に解決される字句。
fn core_number() -> impl Strategy<Value = String> {
  prop_oneof![
    "[-+]?[0-9]{1,24}",
    "[-+]?[0-9]{1,6}\\.[0-9]{0,8}",
    "[-+]?\\.[0-9]{1,6}",
    "[-+]?[0-9]{1,4}(\\.[0-9]{1,3})?[eE][-+]?[0-9]{1,3}",
    "0x[0-9a-fA-F]{1,8}",
    "0o[0-7]{1,8}",
    prop::sample::select(&[".inf", "-.inf", "+.INF", ".nan", ".NaN"][..]).prop_map(str::to_string),
  ]
}

fn unknown_key() -> impl Strategy<Value = String> {
  "zz_[a-z_]{1,10}"
}

proptest! {
  #![proptest_config(pbt(64))]

  #[test]
  fn pbt_class_01_broken_yaml_is_always_a_syntax_error(tail in prop::sample::select(BROKEN_TAILS)) {
    let yaml = format!("{}{tail}", ConfigDoc::valid(1).render());
    prop_assert!(rejected(&yaml).has_code(Code::Syntax));
  }

  #[test]
  fn pbt_class_01_invalid_utf8_empty_and_comment_only_are_syntax_errors(
    cut in 0usize..400, blank in "[ \t\n]{0,20}", comment in "# [a-z ]{0,30}\n"
  ) {
    let mut bytes = ConfigDoc::valid(1).render().into_bytes();
    let at = cut.min(bytes.len());
    bytes.insert(at, 0xFF);
    let invalid = String::from_utf8_lossy(&bytes).into_owned();
    let replaced = invalid.contains(char::REPLACEMENT_CHARACTER);
    prop_assert!(replaced);
    let report = worksteal_runtime::ValidatedConfig::from_yaml(&bytes, &crate::fixtures::FakeEnv::standard());
    prop_assert!(report.err().is_some_and(|r| r.has_code(Code::Syntax)));
    prop_assert!(rejected(&blank).has_code(Code::Syntax));
    let commented = format!("{blank}{comment}");
    prop_assert!(rejected(&commented).has_code(Code::Syntax));
  }

  #[test]
  fn pbt_class_01_arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
    prop_assert!(worksteal_runtime::ValidatedConfig::from_yaml(&bytes, &crate::fixtures::FakeEnv::standard()).is_err());
  }

  #[test]
  fn pbt_class_02_anchor_bombs_are_rejected_before_expansion(levels in 1usize..12, fanout in 2usize..12) {
    let mut yaml = String::from("l0: &l0 [lol]\n");
    for level in 1..=levels {
      let refs = vec![format!("*l{}", level - 1); fanout].join(", ");
      yaml.push_str(&format!("l{level}: &l{level} [{refs}]\n"));
    }
    let report = rejected(&yaml);
    prop_assert!(report.has_code(Code::AliasForbidden));
    prop_assert_eq!(report.violations().len(), 1);
  }

  #[test]
  fn pbt_class_02_anchors_on_valid_fields_and_deep_nesting_are_rejected(depth in 33usize..200, flow in any::<bool>()) {
    let anchored = ConfigDoc::valid(1).repo(0, "max_workers", "&workers 2").render();
    prop_assert!(rejected(&anchored).has_code(Code::AliasForbidden));
    let nested = if flow {
      format!("deep: {}{}\n", "[".repeat(depth), "]".repeat(depth))
    } else {
      (0..depth).map(|i| format!("{}k{i}:\n", "  ".repeat(i))).collect()
    };
    prop_assert!(rejected(&nested).has_code(Code::DepthExceeded));
  }

  #[test]
  fn pbt_class_03_unknown_keys_are_rejected_at_their_path(
    key in unknown_key(), section in prop::sample::select(SECTIONS), repo_section in prop::sample::select(REPO_SECTIONS)
  ) {
    let top_path = format!("{section}{key}");
    assert_rejects(&ConfigDoc::valid(1).top(&top_path, "1").render(), Code::UnknownField, &top_path);
    let repo_path = format!("{repo_section}{key}");
    let yaml = ConfigDoc::valid(2).repo(1, &repo_path, "x").render();
    assert_rejects(&yaml, Code::UnknownField, &format!("repositories[1].{repo_path}"));
  }

  #[test]
  fn pbt_class_04_type_mismatch_is_never_coerced(
    field in prop::sample::select(INT_FIELDS),
    repo_field in prop::sample::select(REPO_INT_FIELDS),
    int_value in prop::sample::select(&["\"10\"", "'10'", "true", "[1]", "{a: 1}", "ten", "0x10", "1.5", "~"][..]),
    bool_field in prop::sample::select(BOOL_FIELDS),
    bool_value in prop::sample::select(&["yes", "no", "on", "1", "0", "\"true\"", "[true]"][..]),
  ) {
    assert_rejects(&ConfigDoc::valid(1).top(field.0, int_value).render(), Code::TypeMismatch, field.0);
    let yaml = ConfigDoc::valid(1).repo(0, repo_field.0, int_value).render();
    assert_rejects(&yaml, Code::TypeMismatch, &format!("repositories[0].{}", repo_field.0));
    assert_rejects(&ConfigDoc::valid(1).top(bool_field, bool_value).render(), Code::TypeMismatch, bool_field);
  }

  #[test]
  fn pbt_class_04_plain_numbers_in_string_fields_are_never_strings(
    number in core_number(),
    field in prop::sample::select(STRING_FIELDS),
    repo_field in prop::sample::select(REPO_STRING_FIELDS),
    list in prop::sample::select(REPO_STRING_LISTS),
  ) {
    assert_rejects(&ConfigDoc::valid(1).top(field, &number).render(), Code::TypeMismatch, field);
    let yaml = ConfigDoc::valid(1).repo(0, repo_field, &number).render();
    assert_rejects(&yaml, Code::TypeMismatch, &format!("repositories[0].{repo_field}"));
    let yaml = ConfigDoc::valid(1).repo(0, list, &format!("[{number}]")).render();
    assert_rejects(&yaml, Code::TypeMismatch, &format!("repositories[0].{list}[0]"));
  }

  #[test]
  fn pbt_class_05_negative_zero_and_out_of_range_are_rejected(
    field in prop::sample::select(INT_FIELDS),
    repo_field in prop::sample::select(REPO_INT_FIELDS),
    offset in 1u64..1_000_000,
    below in any::<bool>(),
    negative in any::<bool>(),
  ) {
    for (path, min, max) in [(field.0.to_string(), field.1, field.2), (format!("repositories[0].{}", repo_field.0), repo_field.1, repo_field.2)] {
      let raw = match (below, negative) {
        | (_, true) => format!("-{offset}"),
        | (true, false) if min > 0 => min.saturating_sub(offset).to_string(),
        | _ => (max + offset).to_string(),
      };
      let doc = match path.strip_prefix("repositories[0].") {
        | Some(rest) => ConfigDoc::valid(1).repo(0, rest, &raw),
        | None => ConfigDoc::valid(1).top(&path, &raw),
      };
      assert_rejects(&doc.render(), Code::OutOfRange, &path);
    }
  }

  #[test]
  fn pbt_class_05_ratio_outside_bounds_or_special_is_rejected(
    special in prop::sample::select(&["0.0", "1.2", ".nan", ".NaN", ".inf", "-.inf", "-0.5", "0.049", "0.801", "1"][..]),
    permille in prop::sample::select(&[0u64, 1, 49, 801, 999, 5000][..]),
  ) {
    let path = "global_limits.max_kern_num_files_ratio";
    assert_rejects(&ConfigDoc::valid(1).top(path, special).render(), Code::OutOfRange, path);
    let raw = format!("{}.{:03}", permille / 1000, permille % 1000);
    assert_rejects(&ConfigDoc::valid(1).top(path, &raw).render(), Code::OutOfRange, path);
  }

  #[test]
  fn pbt_class_05_ratio_lexeme_converts_exactly(permille in 50u64..=800) {
    let raw = format!("0.{permille:03}");
    let config = load(&ConfigDoc::valid(1).top("global_limits.max_kern_num_files_ratio", &raw).render());
    prop_assert_eq!(config.expect("in-range ratio").global_limits().max_kern_num_files_ratio.get(), u16::try_from(permille).unwrap_or(0));
  }
}

fn assert_well_formed_result(bytes: &[u8]) -> Result<(), TestCaseError> {
  if let Err(report) = worksteal_runtime::ValidatedConfig::from_yaml(bytes, &FakeEnv::standard()) {
    prop_assert!(!report.violations().is_empty());
    prop_assert!(
      report.violations().iter().all(|v| !v.message().contains("without a recorded violation")),
      "{}",
      report
    );
  }
  Ok(())
}

proptest! {
  #![proptest_config(pbt(16))]

  #[test]
  fn pbt_class_01_oversized_input_is_rejected_before_parsing(extra in 1usize..65_536) {
    let base = ConfigDoc::valid(1).render();
    let padding = "#".repeat(MAX_INPUT_BYTES + extra - base.len());
    assert_rejects(&format!("{base}{padding}"), Code::TooLarge, "");
  }

  #[test]
  fn pbt_class_02_node_floods_are_rejected(count in 10_001usize..12_000) {
    let flood = format!("items: [{}]\n", vec!["1"; count].join(", "));
    prop_assert!(rejected(&flood).has_code(Code::TooLarge));
  }
}

proptest! {
  #![proptest_config(pbt(256))]

  #[test]
  fn pbt_class_01_yaml_shaped_noise_never_panics(text in "[a-z0-9 :\\-\\[\\]{},&*!|>'\"#~.?\n\t]{0,256}") {
    assert_well_formed_result(text.as_bytes())?;
  }

  #[test]
  fn pbt_class_01_spliced_sample_never_panics(cut in 0usize..4096, len in 0usize..64, insert in "[ -~\n]{0,32}") {
    let sample = schema_sample("### 5.1").into_bytes();
    let at = cut.min(sample.len());
    let end = (at + len).min(sample.len());
    let mut bytes = sample[..at].to_vec();
    bytes.extend_from_slice(insert.as_bytes());
    bytes.extend_from_slice(&sample[end..]);
    assert_well_formed_result(&bytes)?;
  }
}

const MAX_INPUT_BYTES: usize = 1_048_576;
