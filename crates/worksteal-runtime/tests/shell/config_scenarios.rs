//! 起動時の Fail-First と原子的な再読込（SC-023・SC-025・SC-036・REV28-007・REV28-009・Q-3c-1）。

use worksteal_domain::{OrcaWorkerStatus, TimestampSecs};
use worksteal_runtime::{
  CommitBatch, CommitReceipt, CommitSink, ConfigErrorCode, ConfigInput, ControlReply, CoreGateway, HeartbeatInput,
  IdempotencyKey, LieutenantNotice, OrcaStatusSample, PortError, PortErrorKind, PreparedStep, RuntimeCore,
  RuntimeEnvelope, RuntimeInput, SqliteStore, StartupOutcome, StoreError, TimerInput, ValidatedConfig,
  WorktreeActivity,
};

use crate::support::{RepoSpec, World, config_yaml, env, healthy_budget, repo};

fn boot_rejected(yaml: &str) -> (StartupOutcome, World) {
  let world = World::start(&[RepoSpec::new("acme/alpha", 2)], false);
  let fresh = world.dir.path().join("fresh");
  std::fs::create_dir_all(&fresh).expect("fresh dir");
  let path = fresh.join("worksteal.yaml");
  std::fs::write(&path, yaml).expect("write config");
  let outcome = match StartupOutcome::boot(&path, &env(), healthy_budget()) {
    | Ok(_) => panic!("expected the configuration to be rejected:\n{yaml}"),
    | Err(outcome) => outcome,
  };
  (outcome, world)
}

#[test]
fn sc_023_invalid_config_fails_first() {
  let base_dir = tempfile::tempdir().expect("tempdir");
  let db = base_dir.path().join("never").join("created.db");
  let valid = config_yaml(&db, &[RepoSpec::new("acme/alpha", 2)], false);
  let duplicate = config_yaml(&db, &[RepoSpec::new("acme/alpha", 2), RepoSpec::new("acme/alpha", 1)], false);
  let cases = [
    ("必須キー schema_version の欠落", valid.replace("schema_version: 1\n", ""), ConfigErrorCode::MissingField),
    ("max_workers に文字列", valid.replace("max_workers: 2", "max_workers: two"), ConfigErrorCode::TypeMismatch),
    ("max_workers に 0", valid.replace("max_workers: 2", "max_workers: 0"), ConfigErrorCode::OutOfRange),
    (
      "max_kern_num_files_ratio に 1.2",
      format!("{valid}global_limits:\n  max_kern_num_files_ratio: 1.2\n"),
      ConfigErrorCode::OutOfRange,
    ),
    ("同一 owner/repo の重複", duplicate, ConfigErrorCode::DuplicateRepo),
    ("未知キーの混入", format!("bogus_key: 1\n{valid}"), ConfigErrorCode::UnknownField),
  ];
  for (case, yaml, code) in cases {
    let (outcome, world) = boot_rejected(&yaml);
    let report = ValidatedConfig::from_yaml(yaml.as_bytes(), &env()).expect_err("rejected by the validator");
    assert_eq!(outcome.exit_code(), 2, "{case}");
    assert!(report.has_code(code), "{case}: {report}");
    for violation in report.violations() {
      let line = format!("{} {}: {}", violation.code(), violation.path(), violation.message());
      assert!(outcome.stderr().contains(&line), "{case}: stderr lacks `{line}`:\n{}", outcome.stderr());
    }
    assert!(!outcome.database_created(), "{case}");
    assert!(!db.exists() && !db.parent().is_some_and(std::path::Path::exists), "{case}: database was created");
    assert!(world.orca.calls().is_empty() && world.git.calls().is_empty(), "{case}: ports were called");
  }
}

#[test]
fn sc_023_oversized_config_rejected_before_read() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("worksteal.yaml");
  std::fs::write(&path, vec![b'#'; 1_048_577]).expect("write oversized");
  let outcome = match StartupOutcome::boot(&path, &env(), healthy_budget()) {
    | Ok(_) => panic!("oversized configuration must be rejected"),
    | Err(outcome) => outcome,
  };
  assert_eq!(outcome.exit_code(), 2);
  assert!(outcome.stderr().starts_with("CFG_TOO_LARGE <root>: "), "{}", outcome.stderr());
  assert!(!outcome.database_created());
  let exact = worksteal_runtime::read_config_bounded(&path);
  assert!(matches!(exact, Err(v) if v.code() == ConfigErrorCode::TooLarge));
  std::fs::write(&path, vec![b'#'; 1_048_576]).expect("write limit");
  assert_eq!(worksteal_runtime::read_config_bounded(&path).map(|b| b.len()), Ok(1_048_576));
}

/// 再読込の失敗の後に変わってはならないもの（設定・ハッシュ・ドメインの表）。
fn active_state(world: &World) -> (String, String, String) {
  (world.core().view().config().config_hash().to_hex(), world.config_hash_in_db(), world.domain_dump())
}

fn reload(world: &mut World) -> Vec<ControlReply> {
  let report = world.drive(RuntimeInput::Config(ConfigInput::ReloadRequested));
  assert!(report.fatal.is_none(), "reload must not be fatal: {:?}", report.fatal);
  report.replies
}

fn reload_failed_notices(world: &World) -> Vec<IdempotencyKey> {
  world
    .notifier
    .delivered()
    .iter()
    .filter(|m| matches!(m.body, LieutenantNotice::ReloadFailed { .. }))
    .map(|m| m.idempotency_key.clone())
    .collect()
}

#[test]
fn sc_025_invalid_reload_keeps_active_config() {
  let mut world = World::start(&[RepoSpec::new("acme/alpha", 2)], false);
  let before = active_state(&world);
  assert_eq!(before.0, before.1, "the applied configuration hash is recorded at startup");
  world.rewrite_config("schema_version: 1\nrepositories: not-a-list\n");
  let replies = reload(&mut world);
  assert!(matches!(replies.as_slice(), [ControlReply::ReloadRejected(v)] if !v.is_empty()), "{replies:?}");
  assert_eq!(active_state(&world), before);
  assert_eq!(world.core().view().config().repositories()[0].max_workers.get(), 2);
  assert_eq!(world.core().view().counters().config_reload_failures, 1);
  let rows = world.outbox_status("reload-failed:");
  assert_eq!(rows, vec!["delivered".to_string()]);
  assert_eq!(reload_failed_notices(&world).len(), 1);
}

#[test]
fn reload_failure_keys_survive_restart() {
  let mut world = World::start(&[RepoSpec::new("acme/alpha", 2)], false);
  let valid = std::fs::read_to_string(world.config_path()).expect("config");
  world.rewrite_config("schema_version: 1\n");
  reload(&mut world);
  world.rewrite_config(&valid);
  world.boot();
  world.rewrite_config("schema_version: 1\n");
  reload(&mut world);
  let keys = reload_failed_notices(&world);
  assert_eq!(keys.len(), 2, "the second failure after a restart must not reuse the first key: {keys:?}");
  assert_ne!(keys[0], keys[1]);
  assert_eq!(world.outbox_status("reload-failed:").len(), 2);
}

#[test]
fn sc_036_shrink_below_busy_rejected() {
  let mut world = World::start(&[RepoSpec::new("j5ik2o/fraktor-rs", 3)], false);
  for n in 1..=3 {
    world.enqueue("j5ik2o/fraktor-rs", &[n]);
  }
  world.timer(TimerInput::ScheduleRound);
  let pool = &world.core().view().scheduler().pools[0];
  assert_eq!(pool.busy_count(), 3);
  let before = active_state(&world);
  let db = world.db_path();
  world.rewrite_config(&config_yaml(&db, &[RepoSpec::new("j5ik2o/fraktor-rs", 2)], false));
  let replies = reload(&mut world);
  let [ControlReply::ReloadRejected(violations)] = replies.as_slice() else { panic!("{replies:?}") };
  assert!(violations.iter().any(|v| v.code == ConfigErrorCode::ShrinkBelowBusy), "{violations:?}");
  assert_eq!(active_state(&world), before);
  assert_eq!(world.core().view().config().repositories()[0].max_workers.get(), 3);
  assert_eq!(world.core().view().scheduler().pools[0].max_workers.get(), 3);
  assert_eq!(world.core().view().counters().config_reload_failures, 1);
}

/// 確定（`persist`）だけを 1 回失敗させる書き込み口。
struct FailingSink {
  inner: SqliteStore,
  fail_next_persist: bool,
}

impl CommitSink for FailingSink {
  const EMITS_REQUESTS: bool = true;

  fn prune(&mut self, webhook_before: TimestampSecs, audit_before: TimestampSecs) -> Result<(), StoreError> {
    self.inner.prune(webhook_before, audit_before).map(|_| ())
  }

  fn latest_owner(
    &self,
    repo: &worksteal_runtime::RepoId,
    task: &worksteal_runtime::TaskUlid,
  ) -> Result<Option<worksteal_runtime::DispatchRecord>, StoreError> {
    self.inner.latest_owner(repo, task)
  }

  fn launch_confirmed(
    &self,
    repo: &worksteal_runtime::RepoId,
    task: &worksteal_runtime::TaskUlid,
    epoch: worksteal_domain::FencingEpoch,
  ) -> Result<bool, StoreError> {
    self.inner.launch_confirmed(repo, task, epoch)
  }

  fn outbox_counts(&self) -> Result<Vec<(String, u64)>, StoreError> {
    self.inner.outbox_counts()
  }

  fn persist(&mut self, step: PreparedStep, batch: &CommitBatch) -> Result<CommitReceipt, StoreError> {
    if std::mem::take(&mut self.fail_next_persist) {
      return Err(StoreError::Io(std::io::Error::other("injected persist failure")));
    }
    self.inner.persist(step, batch)
  }

  fn persist_side(&mut self, batch: &CommitBatch, at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError> {
    self.inner.persist_side(batch, at)
  }
}

#[test]
fn reload_store_failure_keeps_active_config() {
  let world = World::start(&[RepoSpec::new("acme/alpha", 2)], false);
  let old_hash = world.config_hash_in_db();
  let db = world.db_path();
  let store = SqliteStore::open(&db, 5_000).expect("open");
  let gateway = CoreGateway::hydrate(store.load().expect("load"), healthy_budget()).expect("hydrate");
  let shell = store.load_shell().expect("shell");
  let config = world.core().view().config().clone();
  let mut core = RuntimeCore::new(gateway, FailingSink { inner: store, fail_next_persist: true }, config, shell);
  let grown = config_yaml(&db, &[RepoSpec::new("acme/alpha", 3)], false);
  let env = crate::support::env();
  let input = RuntimeInput::Config(ConfigInput::ConfigRead { bytes: grown.into_bytes(), env });
  let out = core.handle(RuntimeEnvelope { now: TimestampSecs::new(world.now), input });
  assert!(out.fatal.is_some(), "the injected persist failure is fatal");
  assert_eq!(core.view().config().config_hash().to_hex(), old_hash, "the configuration was swapped too early");
  assert_eq!(core.view().scheduler().pools[0].max_workers.get(), 2);
  drop(core);
  assert_eq!(world.config_hash_in_db(), old_hash);
  let restored = SqliteStore::open(&db, 5_000).expect("reopen").load().expect("load");
  assert_eq!(restored.pools[0].max_workers.get(), 2);
  assert_eq!(restored.pools[0].slots.len(), 2);
}

#[test]
fn reload_grow_and_add_remove_pool_atomic() {
  let mut world = World::start(&[RepoSpec::new("acme/alpha", 2), RepoSpec::new("acme/beta", 1)], false);
  let beta_task = world.enqueue("acme/beta", &[7]);
  world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "down"));
  world.timer(TimerInput::ScheduleRound);
  assert!(world.lease_epoch("acme/beta", &beta_task).is_some(), "beta is busy");
  let db = world.db_path();
  let target = config_yaml(&db, &[RepoSpec::new("acme/alpha", 3), RepoSpec::new("acme/gamma", 1)], false);
  world.rewrite_config(&target);

  let before = active_state(&world);
  let replies = reload(&mut world);
  let [ControlReply::ReloadRejected(violations)] = replies.as_slice() else { panic!("{replies:?}") };
  assert!(violations.iter().any(|v| v.code == ConfigErrorCode::RepoRemovalBusy), "{violations:?}");
  assert_eq!(active_state(&world), before, "grow and add must not happen when the removal is rejected");
  assert_eq!(world.core().view().scheduler().pools.len(), 2);

  let worker = world.task_worker("acme/beta", &beta_task);
  let epoch = world.lease_epoch("acme/beta", &beta_task).expect("leased");
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo("acme/beta"),
    worker,
    epoch,
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  }));
  assert_eq!(world.lease_epoch("acme/beta", &beta_task), None, "the failed worker's lease expired");

  let replies = reload(&mut world);
  assert!(matches!(replies.as_slice(), [ControlReply::Reloaded(..)]), "{replies:?}");
  let view = world.core().view();
  let names: Vec<&str> =
    view.scheduler().pools.iter().map(|p| view.interns().repo_id(p.repo_key).expect("repo").as_str()).collect();
  assert_eq!(names, vec!["acme/alpha", "acme/gamma"]);
  assert_eq!(view.scheduler().pools[0].slots.len(), 3);
  assert_eq!(view.config().config_hash().to_hex(), world.config_hash_in_db());
  let spawn = world.outbox_status("spawn:acme/beta:");
  assert_eq!(spawn, vec!["superseded".to_string()], "RR27-003: the removed pool's undelivered launch is superseded");
  let interrupts = world.outbox_status("interrupt:acme/beta:");
  assert_eq!(interrupts, vec!["delivered".to_string()], "the interrupt of the removed pool is still delivered");
}
