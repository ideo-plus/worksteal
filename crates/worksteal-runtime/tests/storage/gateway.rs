//! hydrate の Fail-First 拒否と、copy-apply-swap（永続化に失敗したらメモリを変えない）。

use worksteal_domain::{DomainError, IssueNumber, PriorityTier, TaskKey, TimestampSecs};
use worksteal_runtime::{
  CoreGateway, GatewayCommand, GatewayError, HydrateError, SqliteStore, StoreError, TaskCommand, TaskUlid, TickCommand,
};

use crate::support::{Fixture, add_pool, budget, register, repo};

fn enqueue(key: u64, issue: u64) -> GatewayCommand {
  GatewayCommand::Task {
    repo: repo("acme/alpha"),
    command: TaskCommand::Enqueue {
      key: TaskKey::new(0, key),
      linked_issues: vec![IssueNumber::new(issue).expect("issue")],
      parent_issue: None,
      blocked_by_issues: vec![],
      priority: PriorityTier::Normal,
    },
  }
}

fn schedule() -> GatewayCommand {
  GatewayCommand::Tick { repo: repo("acme/alpha"), command: TickCommand::ScheduleAndSteal }
}

fn seeded() -> Fixture {
  let mut fixture = Fixture::new();
  assert!(fixture.apply(add_pool("acme/alpha", 2), 10));
  assert!(fixture.apply(register("acme/alpha", "w-1"), 10));
  assert!(fixture.apply(enqueue(1, 11), 20));
  assert!(fixture.apply(enqueue(2, 12), 20));
  fixture
}

#[test]
fn hydrate_rejects_ill_formed_pool_with_diagnostics_and_exit_code_3() {
  let fixture = seeded();
  let task = TaskUlid::from_key(TaskKey::new(0, 1));
  // スキーマは通るが `WellFormed`（`Assigned ⇔ リースあり`）を破る：リースのない `Assigned`。
  fixture.raw().execute("UPDATE tasks SET state = 'Assigned' WHERE task_key = ?1", [task.as_str()]).expect("corrupt");
  let input = fixture.store.load().expect("rows still load");
  let Err(error) = CoreGateway::hydrate(input, budget(true)) else {
    panic!("hydrate accepted an ill-formed pool");
  };
  assert_eq!(error.exit_code(), 3);
  let HydrateError::PoolRejected { repo: rejected, error: domain, diagnostics } = &error else {
    panic!("unexpected error {error:?}");
  };
  assert_eq!(rejected.as_str(), "acme/alpha");
  assert_eq!(*domain, DomainError::PoolNotWellFormed);
  assert!(diagnostics.iter().any(|d| d.contains(task.as_str()) && d.contains("Assigned")), "{diagnostics:?}");
  assert!(error.to_string().contains(task.as_str()));
}

#[test]
fn hydrate_rejects_lease_not_below_next_epoch_as_stale() {
  let mut fixture = seeded();
  assert!(fixture.apply(schedule(), 30));
  fixture.raw().execute_batch("DROP TRIGGER scheduler_meta_epoch_monotonic;").expect("drop trigger");
  fixture.raw().execute("UPDATE scheduler_meta SET next_epoch = 1", []).expect("rewind");
  let error = CoreGateway::hydrate(fixture.store.load().expect("load"), budget(true)).expect_err("stale lease");
  let HydrateError::PoolRejected { error: DomainError::StaleEpoch, diagnostics, .. } = error else {
    panic!("expected StaleEpoch, got {error:?}");
  };
  assert!(diagnostics.iter().any(|d| d.contains("not below next_epoch")), "{diagnostics:?}");
}

/// 永続化が失敗したら、メモリ状態（キー対応表・確定済みステップ数を含む）と DB の両方が 1 ビットも変わらない。
#[test]
fn failed_persistence_leaves_memory_and_database_untouched() {
  let mut fixture = seeded();
  let before = fixture.gateway.clone();
  let rows_before = fixture.store.load().expect("load");

  // ゲートウェイが次に発行する `WorkerKey`（最大 + 1 = 2）を、ゲートウェイの知らない行で先に使っておく。
  fixture
    .raw()
    .execute_batch(
      "INSERT INTO repo_state (repo_id, repo_key, max_workers, paused) VALUES ('x/hidden', 99, 1, 0);
       INSERT INTO worker_slots (repo_id, worker_id, worker_key, slot_order, state) VALUES ('x/hidden', 'h', 2, 0, 'Idle');",
    )
    .expect("conflicting row");
  let rows_with_conflict = fixture.store.load().expect("load");

  let step = fixture.gateway.prepare(register("acme/alpha", "w-2"), TimestampSecs::new(40)).expect("prepare");
  assert!(matches!(fixture.store.commit(&step), Err(StoreError::Sqlite(_))));
  drop(step);
  assert_eq!(fixture.gateway, before);
  assert_eq!(format!("{:?}", fixture.gateway), format!("{before:?}"));
  assert_eq!(fixture.store.load().expect("load"), rows_with_conflict);
  assert_ne!(rows_with_conflict, rows_before);

  // 遷移が拒否された場合も、何も書かず何も変えない。
  let rejected = fixture.gateway.prepare(enqueue(3, 11), TimestampSecs::new(41));
  assert_eq!(rejected.map(|_| ()), Err(GatewayError::Rejected(DomainError::IssueAlreadyOwned)));
  assert_eq!(fixture.gateway, before);
}

#[test]
fn stale_prepared_step_is_rejected_by_store_and_gateway() {
  let mut fixture = seeded();
  let first = fixture.gateway.prepare(schedule(), TimestampSecs::new(50)).expect("prepare first");
  let second = fixture.gateway.prepare(enqueue(3, 13), TimestampSecs::new(50)).expect("prepare second");
  fixture.store.commit(&first).expect("persist first");
  fixture.gateway.commit(first).expect("commit first");
  let before = fixture.gateway.clone();
  assert!(matches!(fixture.store.commit(&second), Err(StoreError::StaleStep { expected: 4 })));
  assert!(matches!(fixture.gateway.commit(second), Err(GatewayError::StaleStep { prepared_at: 4, current: 5 })));
  assert_eq!(fixture.gateway, before);
  assert_eq!(fixture.reloaded(), fixture.gateway);
}

#[test]
fn assignment_writes_outbox_and_audit_rows_in_the_same_commit() {
  let mut fixture = seeded();
  assert!(fixture.apply(schedule(), 60));
  let db = fixture.raw();
  let (key, effect, status, payload): (String, String, String, String) = db
    .query_row("SELECT idempotency_key, effect_type, status, payload_json FROM outbox_entries", [], |row| {
      Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .expect("one outbox row");
  let task = TaskUlid::from_key(TaskKey::new(0, 1));
  assert_eq!(key, format!("spawn:acme/alpha:{task}:1"));
  assert_eq!((effect.as_str(), status.as_str()), ("SpawnWorker", "pending"));
  assert!(payload.contains("\"worker_id\":\"w-1\"") && payload.contains(task.as_str()), "{payload}");
  let audits: i64 = db
    .query_row("SELECT count(*) FROM audit_events WHERE commit_seq = 5 AND event_type = 'TaskAssigned'", [], |row| {
      row.get(0)
    })
    .expect("audit");
  assert_eq!(audits, 1);
}

#[test]
fn reopened_database_passes_schema_check_and_restores_state() {
  let mut fixture = seeded();
  assert!(fixture.apply(schedule(), 70));
  let expected = fixture.gateway.clone();
  let path = fixture.path();
  drop(fixture.store);
  let store = SqliteStore::open(&path, 1_000, "other-config").expect("reopen");
  assert_eq!(CoreGateway::hydrate(store.load().expect("load"), budget(true)).expect("hydrate"), expected);
}

#[test]
fn values_beyond_sqlite_integer_are_rejected_before_any_write() {
  let mut fixture = seeded();
  let before = (fixture.gateway.clone(), fixture.store.load().expect("load"));
  let beyond = TimestampSecs::new(i64::MAX as u64 + 1);
  let step = fixture.gateway.prepare(schedule(), beyond).expect("prepare");
  assert!(matches!(fixture.store.commit(&step), Err(StoreError::OutOfRange { .. })));
  assert_eq!((fixture.gateway.clone(), fixture.store.load().expect("load")), before);
}

#[test]
fn corrupt_value_that_passes_check_is_rejected_on_load_with_exit_code_3() {
  let fixture = seeded();
  // 26 文字なので `CHECK (length(current_task) = 26)` は通るが、`I` は Crockford Base32 にない。
  fixture.raw().execute("UPDATE worker_slots SET current_task = 'IIIIIIIIIIIIIIIIIIIIIIIIII'", []).expect("corrupt");
  let error = fixture.store.load().expect_err("corrupt ULID");
  assert!(matches!(error, StoreError::Corrupt { column: "worker_slots.current_task", .. }), "{error:?}");
  assert_eq!(error.exit_code(), 3);
}
