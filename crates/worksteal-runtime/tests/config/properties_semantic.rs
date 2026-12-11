//! config-schema §4 PBT クラス 6〜11（上限逆転・禁止モデル・バインドアドレス・一意性・空配列・再読込原子性）。

use proptest::prelude::*;
use worksteal_runtime::{ActiveConfig, ConfigErrorCode as Code};

use crate::fixtures::{ConfigDoc, FakeEnv, assert_rejects, load, pbt, rejected};

fn mixed_case(text: &str, mask: u64) -> String {
  text.chars().enumerate().map(|(i, c)| if mask >> (i % 64) & 1 == 1 { c.to_ascii_uppercase() } else { c }).collect()
}

proptest! {
  #![proptest_config(pbt(64))]

  #[test]
  fn pbt_class_06_inverted_bounds_are_inconsistent(
    interval in 10u64..=300, extra in 0u64..=300, initial in 2u64..=600, gap in 1u64..=600,
    steps in prop::collection::vec(1u64..=86_400, 2..6), drop_at in 1usize..6,
  ) {
    let timeout = (interval + extra).min(300).max(interval);
    let yaml = ConfigDoc::valid(1).top("polling.interval_sec", &interval.to_string()).top("polling.timeout_sec", &timeout.to_string()).render();
    assert_rejects(&yaml, Code::Inconsistent, "polling.timeout_sec");
    let max = initial.saturating_sub(gap).max(1);
    prop_assume!(max < initial);
    let yaml = ConfigDoc::valid(1).top("polling.backoff_initial_sec", &initial.to_string()).top("polling.backoff_max_sec", &max.to_string()).render();
    assert_rejects(&yaml, Code::Inconsistent, "polling.backoff_max_sec");
    let mut sorted = steps.clone();
    sorted.sort_unstable();
    let at = drop_at.min(sorted.len() - 1);
    prop_assume!(sorted[at - 1] > 1);
    sorted[at] = sorted[at - 1] - 1;
    let raw = format!("[{}]", sorted.iter().map(u64::to_string).collect::<Vec<_>>().join(", "));
    let yaml = ConfigDoc::valid(1).repo(0, "retry.max_attempts", "1").repo(0, "retry.backoff_secs", &raw).render();
    assert_rejects(&yaml, Code::Inconsistent, &format!("repositories[0].retry.backoff_secs[{at}]"));
  }

  #[test]
  fn pbt_class_07_models_matching_forbidden_globs_are_rejected(
    fragment in "[a-z0-9]{1,6}", prefix in "[a-z0-9-]{0,8}", suffix in "[a-z0-9-]{0,8}", mask in any::<u64>(), slot in 0usize..3,
  ) {
    let pattern = format!("*{}*", mixed_case(&fragment, mask.rotate_left(7)));
    let model = mixed_case(&format!("{prefix}{fragment}{suffix}"), mask);
    let mut models = vec!["safe-model".to_string(), "other-model".to_string()];
    prop_assume!(!models.iter().any(|m| m.contains(&fragment)));
    let index = slot.min(models.len());
    models.insert(index, model.clone());
    let list = format!("[{}]", models.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(", "));
    let yaml = ConfigDoc::valid(1).repo(0, "allowed_models", &list).repo(0, "forbidden_models", &format!("[\"{pattern}\"]")).render();
    assert_rejects(&yaml, Code::ForbiddenModel, &format!("repositories[0].allowed_models[{index}]"));
    let open = ConfigDoc::valid(1).repo(0, "allowed_models", &list).repo(0, "forbidden_models", "[]").render();
    prop_assert!(load(&open).is_ok(), "forbidden_models: [] must not reject {model}");
  }

  #[test]
  fn pbt_class_08_bind_addresses_follow_their_policies(
    octets in (1u8..=223, any::<u8>(), any::<u8>(), 1u8..=254), junk in "[a-z][a-z0-9-]{0,15}",
  ) {
    prop_assume!(octets.0 != 127);
    let ip = format!("{}.{}.{}.{}", octets.0, octets.1, octets.2, octets.3);
    assert_rejects(&ConfigDoc::valid(1).top("webhook.bind_addr", &ip).render(), Code::ForbiddenValue, "webhook.bind_addr");
    assert_rejects(&ConfigDoc::valid(1).top("webhook.bind_addr", "0.0.0.0").render(), Code::ForbiddenValue, "webhook.bind_addr");
    prop_assert!(load(&ConfigDoc::valid(1).top("metrics.bind_addr", &ip).render()).is_ok());
    prop_assert!(load(&ConfigDoc::valid(1).top("metrics.bind_addr", "0.0.0.0").render()).is_ok());
    prop_assert!(load(&ConfigDoc::valid(1).top("webhook.bind_addr", "\"::1\"").render()).is_ok());
    let loopback = format!("127.{}.{}.{}", octets.1, octets.2, octets.3);
    prop_assert!(load(&ConfigDoc::valid(1).top("webhook.bind_addr", &loopback).render()).is_ok());
    let mapped = format!("\"::ffff:127.{}.{}.{}\"", octets.1, octets.2, octets.3);
    assert_rejects(&ConfigDoc::valid(1).top("webhook.bind_addr", &mapped).render(), Code::ForbiddenValue, "webhook.bind_addr");
    let junk = format!("\"{junk}\"");
    assert_rejects(&ConfigDoc::valid(1).top("metrics.bind_addr", &junk).render(), Code::InvalidFormat, "metrics.bind_addr");
  }

  #[test]
  fn pbt_class_09_duplicates_and_port_conflicts_are_rejected(
    count in 2usize..5, dup in 1usize..5, slash in "/{1,3}", trailing in prop::sample::select(&["", "/", "/.", "/x/.."][..]), port in 1024u16..=65_535,
  ) {
    let dup = dup.min(count - 1);
    let base = || ConfigDoc::valid(count);
    assert_rejects(&base().repo(dup, "repo", "owner0/repo0").render(), Code::DuplicateRepo, &format!("repositories[{dup}].repo"));
    let id = "00000000-0000-4000-8000-000000000000";
    assert_rejects(&base().repo(dup, "orca_repo_id", id).render(), Code::DuplicateOrcaRepoId, &format!("repositories[{dup}].orca_repo_id"));
    let path = format!("/srv{slash}repos/repo0{trailing}");
    let yaml = base().repo(dup, "local_clone_path", &path).render();
    assert_rejects(&yaml, Code::DuplicateClonePath, &format!("repositories[{dup}].local_clone_path"));
    let yaml = base().top("webhook.port", &port.to_string()).top("metrics.port", &port.to_string()).render();
    assert_rejects(&yaml, Code::PortConflict, "metrics.port");
  }

  #[test]
  fn pbt_class_10_empty_collections_and_short_backoff_are_rejected(attempts in 2u64..=10, len in 1usize..10) {
    let mut empty_repos = ConfigDoc::valid(1);
    empty_repos.repos.clear();
    let yaml = empty_repos.render().replace("repositories:\n", "repositories: []\n");
    assert_rejects(&yaml, Code::EmptyCollection, "repositories");
    assert_rejects(&ConfigDoc::valid(1).repo(0, "allowed_models", "[]").render(), Code::EmptyCollection, "repositories[0].allowed_models");
    assert_rejects(&ConfigDoc::valid(1).repo(0, "retry.backoff_secs", "[]").render(), Code::EmptyCollection, "repositories[0].retry.backoff_secs");
    let required = usize::try_from(attempts - 1).unwrap_or(0);
    let len = len.min(required.saturating_sub(1)).max(1);
    prop_assume!(len < required);
    let raw = format!("[{}]", vec!["30"; len].join(", "));
    let yaml = ConfigDoc::valid(1).repo(0, "retry.max_attempts", &attempts.to_string()).repo(0, "retry.backoff_secs", &raw).render();
    assert_rejects(&yaml, Code::Inconsistent, "repositories[0].retry.backoff_secs");
  }

  #[test]
  fn pbt_class_11_failed_reload_changes_nothing(
    current_workers in 1u16..=64, busy_offset in 0u16..64, kind in 0u8..4, garbage in "[a-z{}\\[\\]:&*!\"' \n-]{0,64}",
    port in 20_000u16..30_000,
  ) {
    let busy = current_workers.saturating_sub(busy_offset % current_workers.max(1)).max(1);
    let base = ConfigDoc::valid(2).repo(0, "max_workers", &current_workers.to_string());
    let mut active = ActiveConfig::new(load(&base.render()).expect("initial"));
    let before = active.clone();
    let hash = active.current().config_hash();
    let next = match kind {
      | 0 => format!("{}{garbage}\nzz_unknown: 1\n", base.render()),
      | 1 => base.clone().top("webhook.port", &port.to_string()).render(),
      | 2 => base.clone().top("storage.sqlite_path", "/elsewhere/state.sqlite3").top("daemon.log_level", "debug").render(),
      | _ => {
        prop_assume!(busy >= 2);
        base.clone().repo(0, "max_workers", &(busy - 1).to_string()).render()
      },
    };
    let result = active.try_reload(next.as_bytes(), &FakeEnv::standard(), |repo| if repo == "owner0/repo0" { busy } else { 0 });
    prop_assert!(result.is_err());
    prop_assert_eq!(&active, &before);
    prop_assert_eq!(active.current().config_hash(), hash);
  }

  #[test]
  fn pbt_class_11_config_hash_ignores_key_order_but_tracks_values(workers in 1u16..=64, other in 1u16..=64) {
    let doc = ConfigDoc::valid(1).repo(0, "max_workers", &workers.to_string());
    let mut reordered = doc.clone();
    reordered.top = reordered.top.remove("schema_version").set("schema_version", "1");
    let a = load(&doc.render()).expect("a");
    let b = load(&reordered.render()).expect("b");
    prop_assert_eq!(a.config_hash(), b.config_hash());
    let c = load(&ConfigDoc::valid(1).repo(0, "max_workers", &other.to_string()).render()).expect("c");
    prop_assert_eq!(a.config_hash() == c.config_hash(), workers == other);
  }
}

#[test]
fn env_references_must_be_set_and_well_formed() {
  let yaml = ConfigDoc::valid(1).render();
  let report = worksteal_runtime::ValidatedConfig::from_yaml(yaml.as_bytes(), &FakeEnv::with(&[])).expect_err("unset");
  assert!(report.contains(Code::EnvVarUnset, "webhook.secret_env"));
  assert_rejects(
    &ConfigDoc::valid(1).top("webhook.secret_env", "ghp_rawsecretvalue").render(),
    Code::InvalidFormat,
    "webhook.secret_env",
  );
  let token = ConfigDoc::valid(1).top("polling.auth_source", "token_env");
  assert_rejects(&token.render(), Code::MissingField, "polling.token_env");
  let config = load(&token.top("polling.token_env", "WORKSTEAL_GH_TOKEN").render()).expect("token env");
  assert!(
    matches!(config.polling().auth, worksteal_runtime::PollingAuthSource::TokenEnv(ref n) if n.as_str() == "WORKSTEAL_GH_TOKEN")
  );
  let disabled = ConfigDoc::valid(1).top("webhook.enabled", "false");
  let mut disabled_no_secret = disabled.clone();
  disabled_no_secret.top = disabled_no_secret.top.remove("webhook.secret_env");
  assert!(load(&disabled_no_secret.render()).is_ok());
  assert_rejects(&disabled.top("polling.enabled", "false").render(), Code::Inconsistent, "polling.enabled");
  assert!(rejected(&ConfigDoc::valid(1).top("storage.wal_mode", "false").render()).has_code(Code::ForbiddenValue));
}

/// 空の Webhook 秘密は、実プロセスの環境（`ProcessEnv`）でも `CFG_ENV_VAR_UNSET` で拒否される（段 3d-1 の前提）。
/// テストから環境変数を書き換えないよう、空の値を持たせた子プロセスでこのテスト自身を実行する。
#[test]
fn an_empty_webhook_secret_in_the_process_environment_is_rejected() {
  const PROBE: &str = "WORKSTEAL_EMPTY_SECRET_PROBE";
  const NAME: &str = "properties_semantic::an_empty_webhook_secret_in_the_process_environment_is_rejected";
  if std::env::var_os(PROBE).is_some() {
    let yaml = ConfigDoc::valid(1).render();
    let report = worksteal_runtime::ValidatedConfig::from_yaml(yaml.as_bytes(), &worksteal_runtime::ProcessEnv)
      .expect_err("an empty secret must be rejected");
    assert!(report.contains(Code::EnvVarUnset, "webhook.secret_env"));
    return;
  }
  let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
    .args(["--exact", NAME, "--test-threads=1"])
    .env(PROBE, "1")
    .env("WORKSTEAL_WEBHOOK_SECRET", "")
    .output()
    .expect("run child");
  let stdout = String::from_utf8_lossy(&output.stdout);
  assert!(output.status.success(), "{stdout}");
  assert!(stdout.contains("1 passed"), "the child must actually run the probe: {stdout}");
}
