//! hydrate の Fail-First 拒否と、copy-apply-swap（永続化に失敗したらメモリを変えない）。

use worksteal_domain::{DomainError, IssueNumber, PriorityTier, TaskKey, TimestampSecs};
use worksteal_runtime::{
  CommitBatch, CoreGateway, GatewayCommand, GatewayError, HydrateError, PoolCommand, SqliteStore, StoreError,
  TaskCommand, TaskUlid, TickCommand,
};

use crate::support::{Fixture, add_pool, budget, register, repo, state_of};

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
  let expected_step = step.clone();
  let Err(failure) = fixture.store.commit(step, &CommitBatch::default()) else {
    panic!("the conflicting row must make persistence fail");
  };
  let (error, returned) = *failure;
  assert!(matches!(error, StoreError::Sqlite(_)), "{error}");
  // 失敗したら永続化の証明は作られず、元のステップがそのまま返る（`CoreGateway::commit` へは渡せない）。
  assert_eq!(returned, expected_step);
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
  let persisted =
    fixture.store.commit(first, &CommitBatch::default()).map_err(|failure| failure.0).expect("persist first").step;
  fixture.gateway.commit(persisted).expect("commit first");
  let before = fixture.gateway.clone();
  let stale = fixture.store.commit(second, &CommitBatch::default()).map(|_| ()).map_err(|failure| failure.0);
  assert!(matches!(stale, Err(StoreError::StaleStep { expected: 4 })));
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
  let expected = state_of(&fixture.gateway);
  let path = fixture.path();
  drop(fixture.store);
  let mut store = SqliteStore::open(&path, 1_000).expect("reopen");
  let mut gateway = CoreGateway::hydrate(store.load().expect("load"), budget(true)).expect("hydrate");
  assert_eq!(state_of(&gateway), expected);
  let step = gateway.prepare(enqueue(3, 13), TimestampSecs::new(71)).expect("prepare");
  let persisted = store
    .commit(step, &CommitBatch::default())
    .map_err(|failure| failure.0)
    .expect("reopened store accepts its own gateway")
    .step;
  gateway.commit(persisted).expect("commit");
  assert_eq!(gateway.commit_seq(), 6);
}

#[test]
fn missing_scheduler_meta_row_is_corruption_with_exit_code_3() {
  let fixture = seeded();
  fixture.raw().execute("DELETE FROM scheduler_meta", []).expect("delete meta row");
  let error = fixture.store.load().expect_err("missing meta row");
  assert!(matches!(error, StoreError::Corrupt { column: "scheduler_meta.id", .. }), "{error:?}");
  assert_eq!(error.exit_code(), 3);
}

#[test]
fn values_beyond_sqlite_integer_are_rejected_before_any_write() {
  let mut fixture = seeded();
  let before = (fixture.gateway.clone(), fixture.store.load().expect("load"));
  let beyond = TimestampSecs::new(i64::MAX as u64 + 1);
  let step = fixture.gateway.prepare(schedule(), beyond).expect("prepare");
  let failed = fixture.store.commit(step, &CommitBatch::default()).map(|_| ()).map_err(|failure| failure.0);
  assert!(matches!(failed, Err(StoreError::OutOfRange { .. })));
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

/// 同じストアでも、基点の違う `CoreGateway` では永続化済みのステップを確定できない。
#[test]
fn persisted_step_with_another_base_is_rejected_by_gateway() {
  let mut fixture = seeded();
  let mut lagging = fixture.reloaded();
  assert!(fixture.apply(schedule(), 80));
  let step = fixture.gateway.prepare(enqueue(3, 13), TimestampSecs::new(81)).expect("prepare");
  let persisted =
    fixture.store.commit(step, &CommitBatch::default()).map_err(|failure| failure.0).expect("persist").step;
  let before = lagging.clone();
  assert!(matches!(lagging.commit(persisted), Err(GatewayError::StaleStep { prepared_at: 5, current: 4 })));
  assert_eq!(lagging, before);
}

/// 空の DB から作った 2 組は、どちらも `commit_seq = 0` である。同じ基点でも、別のストア・別のゲートウェイの
/// ステップは書かず、確定もしない。
#[test]
fn step_with_the_same_seq_from_another_store_is_rejected_by_store_and_gateway() {
  let mut first = Fixture::new();
  let mut second = Fixture::new();
  assert_eq!((first.gateway.commit_seq(), second.gateway.commit_seq()), (0, 0));
  let before = (second.gateway.clone(), second.store.load().expect("load"));

  let step = first.gateway.prepare(add_pool("acme/alpha", 2), TimestampSecs::new(1)).expect("prepare");
  let persisted = first
    .store
    .commit(step, &CommitBatch::default())
    .map_err(|failure| failure.0)
    .expect("persist into its own store")
    .step;
  assert!(matches!(second.gateway.commit(persisted), Err(GatewayError::ForeignStep)));

  let step = first.gateway.prepare(add_pool("acme/beta", 2), TimestampSecs::new(2)).expect("prepare");
  let foreign = second.store.commit(step, &CommitBatch::default()).map(|_| ()).map_err(|failure| failure.0);
  assert!(matches!(foreign, Err(StoreError::ForeignStep)));
  assert_eq!((second.gateway.clone(), second.store.load().expect("load")), before);
}

#[test]
fn audit_rows_resolve_external_ids_and_record_gateway_operations() {
  let mut fixture = seeded();
  assert!(fixture.apply(schedule(), 90));
  assert!(fixture.apply(GatewayCommand::Pool(PoolCommand::SetGlobalPaused { paused: true }), 91));
  assert!(fixture.apply(GatewayCommand::Pool(PoolCommand::SetHostBudget { budget: budget(false) }), 92));
  assert!(fixture.apply(add_pool("acme/beta", 1), 93));
  assert!(fixture.apply(GatewayCommand::Pool(PoolCommand::Remove { repo: repo("acme/beta") }), 94));
  let db = fixture.raw();
  let mut statement = db.prepare("SELECT event_type, repo_id, summary FROM audit_events ORDER BY id").expect("query");
  let rows: Vec<(String, Option<String>, String)> = statement
    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
    .expect("rows")
    .collect::<Result<_, _>>()
    .expect("collect");
  let types: Vec<&str> = rows.iter().map(|(t, _, _)| t.as_str()).collect();
  for expected in [
    "GatewayPoolAdded",
    "GatewayWorkerRegistered",
    "TaskEnqueued",
    "TaskAssigned",
    "GatewayGlobalPauseChanged",
    "GatewayHostBudgetChanged",
    "GatewayPoolRemoved",
  ] {
    assert!(types.contains(&expected), "missing {expected} in {types:?}");
  }
  let task = TaskUlid::from_key(TaskKey::new(0, 1));
  let (_, repo_id, assigned) = rows.iter().find(|(t, _, _)| t == "TaskAssigned").expect("assigned");
  assert_eq!(repo_id.as_deref(), Some("acme/alpha"));
  assert!(assigned.contains("\"worker_id\":\"w-1\"") && assigned.contains(task.as_str()), "{assigned}");
  for (_, _, summary) in &rows {
    assert!(!summary.contains("WorkerKey") && !summary.contains("TaskKey") && !summary.contains("hi:"), "{summary}");
  }
  let registered = rows.iter().find(|(t, _, _)| t == "GatewayWorkerRegistered").expect("registered");
  assert!(registered.2.contains("w-1"));
}

#[test]
fn host_budget_samples_are_audited_only_when_dispatch_permission_changes() {
  let mut fixture = Fixture::new();
  for (now, healthy) in [(1, true), (2, true), (3, false), (4, false), (5, false), (6, true), (7, true)] {
    assert!(fixture.apply(GatewayCommand::Pool(PoolCommand::SetHostBudget { budget: budget(healthy) }), now));
  }
  let db = fixture.raw();
  let mut statement = db
    .prepare("SELECT summary FROM audit_events WHERE event_type = 'GatewayHostBudgetChanged' ORDER BY id")
    .expect("query");
  let summaries: Vec<String> =
    statement.query_map([], |row| row.get(0)).expect("rows").collect::<Result<_, _>>().expect("collect");
  assert_eq!(
    summaries,
    vec![r#"{"allows_dispatch":false}"#.to_string(), r#"{"allows_dispatch":true}"#.to_string()],
    "one row per change of allows_dispatch, none for repeated samples"
  );
}

#[test]
fn audit_rows_read_back_in_order_and_negative_values_are_corrupt() {
  let fixture = seeded();
  let rows =
    worksteal_runtime::ReadOnlySnapshot::audit_events(&fixture.path(), None, 100).expect("read").expect("present");
  assert!(rows.windows(2).all(|pair| pair[0].id < pair[1].id), "ascending ids");
  fixture.raw().execute("UPDATE audit_events SET epoch = -1 WHERE id = 1", []).expect("corrupt epoch");
  assert!(worksteal_runtime::ReadOnlySnapshot::audit_events(&fixture.path(), None, 100).is_err());
  fixture
    .raw()
    .execute("UPDATE audit_events SET epoch = NULL, occurred_at = -1 WHERE id = 1", [])
    .expect("corrupt time");
  assert!(worksteal_runtime::ReadOnlySnapshot::audit_events(&fixture.path(), None, 100).is_err());
}

#[test]
fn outbox_and_dispatch_tables_follow_the_stage_3c_contract() {
  let mut fixture = seeded();
  assert!(fixture.apply(schedule(), 100));
  let db = fixture.raw();
  let (status, attempt, next_at): (String, i64, Option<i64>) = db
    .query_row("SELECT status, attempt, next_at FROM outbox_entries", [], |row| {
      Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
    .expect("outbox row");
  assert_eq!((status.as_str(), attempt, next_at), ("pending", 0, None));
  for status in ["in_flight", "delivered", "failed_retry", "dead_letter", "superseded"] {
    db.execute("UPDATE outbox_entries SET status = ?1", [status]).expect("3c status accepted");
  }
  assert!(db.execute("UPDATE outbox_entries SET status = 'dispatched'", []).is_err());
  assert!(db.execute("UPDATE outbox_entries SET attempt = -1", []).is_err());
  let duplicate = db.execute(
    "INSERT INTO outbox_entries (idempotency_key, commit_seq, effect_index, effect_type, payload_json, status, attempt,
       created_at) SELECT idempotency_key, 99, 0, effect_type, payload_json, 'pending', 0, 0 FROM outbox_entries",
    [],
  );
  assert!(duplicate.expect_err("idempotency key is the primary key").to_string().contains("UNIQUE"));

  let task = TaskUlid::from_key(TaskKey::new(0, 1));
  db.execute(
    "INSERT INTO worker_dispatches (repo_id, worker_id, epoch, task_key, dispatch_id, started_at)
       VALUES ('acme/alpha', 'w-1', 1, ?1, 'd-1', 100)",
    [task.as_str()],
  )
  .expect("dispatch row");
  let latest: (String, i64) = db
    .query_row(
      "SELECT worker_id, epoch FROM worker_dispatches WHERE repo_id = 'acme/alpha' AND task_key = ?1
         ORDER BY epoch DESC LIMIT 1",
      [task.as_str()],
      |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .expect("latest dispatch by task");
  assert_eq!(latest, ("w-1".to_string(), 1));
  let missing_task = db.execute(
    "INSERT INTO worker_dispatches (repo_id, worker_id, epoch, dispatch_id, started_at) VALUES ('acme/alpha', 'w-1', 2, 'd-2', 1)",
    [],
  );
  assert!(missing_task.is_err(), "task_key is required");
}

#[test]
fn reload_of_max_workers_is_audited() {
  let mut fixture = seeded();
  let reload = PoolCommand::ReloadMaxWorkers {
    repo: repo("acme/alpha"),
    max_workers: worksteal_domain::MaxWorkers::new(3).expect("mw"),
  };
  assert!(fixture.apply(GatewayCommand::Pool(reload), 110));
  let (repo_id, summary): (Option<String>, String) = fixture
    .raw()
    .query_row("SELECT repo_id, summary FROM audit_events WHERE event_type = 'GatewayMaxWorkersReloaded'", [], |row| {
      Ok((row.get(0)?, row.get(1)?))
    })
    .expect("reload audit row");
  assert_eq!(repo_id.as_deref(), Some("acme/alpha"));
  assert!(summary.contains("\"max_workers\":3"), "{summary}");
}

/// 削除で空いたワーカーのキーを、同じバッチの追加・拡大のワーカーが使い回しても書ける。失敗は全体を捨てる。
#[test]
fn prepare_batch_removes_grows_and_adds_atomically() {
  let mut fixture = Fixture::new();
  for command in [
    add_pool("acme/alpha", 2),
    register("acme/alpha", "a-1"),
    register("acme/alpha", "a-2"),
    add_pool("acme/beta", 1),
    register("acme/beta", "b-1"),
  ] {
    assert!(fixture.apply(command, 1));
  }
  let reload = |busy_removal: bool| {
    let mut commands = vec![GatewayCommand::Pool(PoolCommand::Remove { repo: repo("acme/beta") })];
    if busy_removal {
      commands.push(GatewayCommand::Pool(PoolCommand::Remove { repo: repo("acme/missing") }));
    }
    commands.extend([
      GatewayCommand::Pool(PoolCommand::ReloadMaxWorkers {
        repo: repo("acme/alpha"),
        max_workers: worksteal_domain::MaxWorkers::new(3).expect("mw"),
      }),
      register("acme/alpha", "a-3"),
      add_pool("acme/gamma", 1),
      register("acme/gamma", "b-1"),
    ]);
    commands
  };
  let before = (fixture.gateway.clone(), fixture.store.load().expect("load"));
  assert!(matches!(
    fixture.gateway.prepare_batch(reload(true), TimestampSecs::new(2)),
    Err(GatewayError::UnknownRepo(_))
  ));
  assert_eq!((fixture.gateway.clone(), fixture.store.load().expect("load")), before, "a failed batch changes nothing");

  let step = fixture.gateway.prepare_batch(reload(false), TimestampSecs::new(2)).expect("batch");
  let receipt = fixture.store.commit(step, &CommitBatch::default()).map_err(|failure| failure.0).expect("persist");
  fixture.gateway.commit(receipt.step).expect("commit");
  let scheduler = fixture.gateway.scheduler();
  let names: Vec<&str> = scheduler
    .pools
    .iter()
    .map(|pool| fixture.gateway.interns().repo_id(pool.repo_key).expect("repo").as_str())
    .collect();
  assert_eq!(names, vec!["acme/alpha", "acme/gamma"]);
  assert_eq!(scheduler.pools[0].slots.len(), 3);
  assert_eq!(fixture.gateway.commit_seq(), before.0.commit_seq() + 1, "one batch is one commit");
  assert_eq!(state_of(&fixture.reloaded()), state_of(&fixture.gateway));
}
