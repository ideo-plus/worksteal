//! REV46-006：`scheduler_meta.orca_run_id` の記録と、起動時の Run の照合。

use rusqlite::params;
use worksteal_domain::TimestampSecs;
use worksteal_runtime::{
  LaunchReconciliation, OrcaRunBinding, ReadOnlySnapshot, SqliteStore, StopReconciliation, StoreError, StoredMeta,
};

use crate::support::Fixture;

fn no_stops(
  _: &str,
  _: (&worksteal_runtime::IdempotencyKey, &worksteal_runtime::IdempotencyKey),
  _: &worksteal_runtime::InterruptOrder,
) -> Result<StopReconciliation, StoreError> {
  panic!("no open stop")
}

const TASK: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

fn insert_launch(fixture: &Fixture, key: &str, effect: &str, status: &str) {
  let db = fixture.raw();
  let epoch = i64::from(key.as_bytes()[0] - b'a' + 1);
  let task = format!("{}{:02}", &TASK[..24], epoch);
  let payload = if effect == "NotifyLieutenant" {
    serde_json::json!({"type": "Notice", "target_bot":"bot", "notice":{"kind":"SnapshotUnavailable","task_ulid":task,"failures":1, "detail":"unavailable"}})
  } else {
    serde_json::json!({"type":"Launch","orca_repo_id":"repo","worker_id":"w-1","task_ulid":task,
      "epoch":epoch,"resume":effect=="ResumeWorker","model":"test","worktree":{"kind":"ChildFromDefaultBranch"},"record_start":false})
  };
  db.execute("INSERT INTO outbox_entries (idempotency_key,commit_seq,effect_index,repo_id,task_key,epoch,effect_type,payload_json,status,attempt,next_at,created_at)
       VALUES (?1,0,(SELECT count(*) FROM outbox_entries),'o/r',?2,?3,?4,?5,?6,1,CASE WHEN ?6='failed_retry' THEN 10 END,0)",
       params![key,task,epoch,effect,payload.to_string(),status]).expect("outbox row");
  if matches!(effect, "SpawnWorker" | "ResumeWorker") && status != "pending" {
    db.execute(
      "INSERT INTO worker_dispatches (repo_id,worker_id,epoch,task_key,started_at) VALUES ('o/r','w-1',?1,?2,0)",
      params![epoch, task],
    )
    .expect("prior delivery");
  }
}

fn meta(fixture: &Fixture) -> StoredMeta {
  ReadOnlySnapshot::inspect(&fixture.path()).expect("inspect")
}

#[test]
fn the_first_run_is_recorded_and_a_repeat_is_unchanged() {
  let mut fixture = Fixture::new();
  assert_eq!(
    meta(&fixture),
    StoredMeta { orca_run_id: None, open_launches: 0, open_interrupts: 0, identified_stops: 0 }
  );
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Recorded);
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Unchanged);
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_1"));
}

#[test]
fn a_changed_run_with_open_launches_is_refused_without_writing() {
  let mut fixture = Fixture::new();
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Recorded);
  insert_launch(&fixture, "a", "SpawnWorker", "in_flight");
  insert_launch(&fixture, "b", "ResumeWorker", "failed_retry");
  insert_launch(&fixture, "c", "SpawnWorker", "delivered");
  insert_launch(&fixture, "d", "NotifyLieutenant", "pending");
  insert_launch(&fixture, "e", "SpawnWorker", "pending");
  assert_eq!(
    meta(&fixture),
    StoredMeta { orca_run_id: Some("run_1".into()), open_launches: 2, open_interrupts: 0, identified_stops: 0 }
  );
  assert_eq!(fixture.store.bind_orca_run("run_2").expect("bind"), OrcaRunBinding::Refused);
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_1"), "a refusal writes nothing");
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Unchanged);
  fixture.raw().execute("UPDATE outbox_entries SET status = 'delivered'", []).expect("settle");
  assert_eq!(
    fixture.store.bind_orca_run("run_2").expect("bind"),
    OrcaRunBinding::Refused,
    "a changed run still requires explicit acknowledgement even after open launches settle"
  );
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_1"));
}

#[test]
fn inspect_rejects_a_drifted_schema() {
  let fixture = Fixture::new();
  fixture.raw().execute_batch("CREATE TABLE extra (x INTEGER)").expect("drift");
  assert!(ReadOnlySnapshot::inspect(&fixture.path()).is_err());
  assert!(ReadOnlySnapshot::load(&fixture.path()).is_err(), "status --offline and --dry-run judge like doctor");
  drop(SqliteStore::open(&fixture.path(), 1_000).expect_err("the writer refuses the drift too"));
}

#[test]
fn a_changed_run_with_only_pending_launches_still_requires_explicit_acknowledgement() {
  let mut fixture = Fixture::new();
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Recorded);
  insert_launch(&fixture, "a", "SpawnWorker", "pending");
  insert_launch(&fixture, "b", "ResumeWorker", "pending");
  assert_eq!(meta(&fixture).open_launches, 0, "pending launches carry no idempotency mark in the old run");
  assert_eq!(fixture.store.bind_orca_run("run_2").expect("bind"), OrcaRunBinding::Refused);
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_1"));
  let (binding, launches) = fixture
    .store
    .acknowledge_orca_run(("run_2", ""), TimestampSecs::new(10), |_, _, _| panic!("no started launch"), &mut no_stops)
    .expect("explicit acknowledge");
  assert_eq!((binding, launches.len()), (OrcaRunBinding::Refused, 0));
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_2"));
  let pending: i64 = fixture
    .raw()
    .query_row("SELECT count(*) FROM outbox_entries WHERE status = 'pending'", [], |row| row.get(0))
    .expect("count");
  assert_eq!(pending, 2, "the pending launches stay for the new run to deliver");
}

fn statuses(fixture: &Fixture) -> Vec<(String, String, Option<String>)> {
  let raw = fixture.raw();
  let mut statement = raw
    .prepare("SELECT idempotency_key, status, last_error_code FROM outbox_entries ORDER BY idempotency_key")
    .expect("prepare");
  let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).expect("query");
  rows.collect::<Result<_, _>>().expect("rows")
}

fn audits(fixture: &Fixture) -> Vec<(Option<String>, String)> {
  let raw = fixture.raw();
  let mut statement = raw
    .prepare("SELECT task_key, summary FROM audit_events WHERE event_type = 'OrcaRunAcknowledged' ORDER BY id")
    .expect("prepare");
  let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).expect("query");
  rows.collect::<Result<_, _>>().expect("rows")
}

#[test]
fn acknowledging_a_changed_run_dead_letters_started_launches_audits_them_and_records_the_run() {
  let mut fixture = Fixture::new();
  let at = TimestampSecs::new(1_800_000_000);
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Recorded);
  insert_launch(&fixture, "a", "SpawnWorker", "in_flight");
  insert_launch(&fixture, "b", "ResumeWorker", "failed_retry");
  insert_launch(&fixture, "c", "SpawnWorker", "pending");
  insert_launch(&fixture, "d", "NotifyLieutenant", "failed_retry");
  let (binding, acknowledged) = fixture
    .store
    .acknowledge_orca_run(
      ("run_2", ""),
      at,
      |old, _, _| {
        assert_eq!(old, Some("run_1"));
        Ok(LaunchReconciliation::NotStarted(None))
      },
      &mut no_stops,
    )
    .expect("acknowledge");
  assert_eq!(binding, OrcaRunBinding::Refused);
  assert_eq!(acknowledged.len(), 2);
  assert_eq!(acknowledged[0].previous_status, "in_flight");
  assert_eq!(acknowledged[1].effect_type, "ResumeWorker");
  let acknowledged_code = Some("OrcaRunNotStarted".to_string());
  assert_eq!(
    statuses(&fixture),
    vec![
      ("a".into(), "dead_letter".into(), acknowledged_code.clone()),
      ("b".into(), "dead_letter".into(), acknowledged_code),
      ("c".into(), "pending".into(), None),
      ("d".into(), "failed_retry".into(), None),
    ]
  );
  let rows = audits(&fixture);
  assert_eq!(rows.len(), 2);
  assert_eq!(rows[1].0, acknowledged[1].task);
  for needle in ["\"from\":\"failed_retry\"", "\"previous_orca_run_id\":\"run_1\"", "\"orca_run_id\":\"run_2\""] {
    assert!(rows[1].1.contains(needle), "{needle} in {}", rows[1].1);
  }
  assert_eq!(
    meta(&fixture),
    StoredMeta { orca_run_id: Some("run_2".into()), open_launches: 0, open_interrupts: 0, identified_stops: 0 }
  );

  let before = statuses(&fixture);
  assert_eq!(
    fixture
      .store
      .acknowledge_orca_run(("run_2", ""), at, |_, _, _| panic!("no previous launch"), &mut no_stops)
      .expect("again"),
    (OrcaRunBinding::Unchanged, Vec::new())
  );
  assert_eq!((statuses(&fixture), audits(&fixture).len()), (before, 2), "a repeat changes nothing");
  assert_eq!(fixture.store.bind_orca_run("run_2").expect("bind"), OrcaRunBinding::Unchanged);
}

#[test]
fn acknowledging_the_same_run_keeps_its_retries_and_an_unrecorded_run_is_recorded() {
  let mut fixture = Fixture::new();
  let at = TimestampSecs::new(1_800_000_000);
  assert_eq!(
    fixture
      .store
      .acknowledge_orca_run(("run_1", ""), at, |_, _, _| panic!("no previous launch"), &mut no_stops)
      .expect("first"),
    (OrcaRunBinding::Recorded, Vec::new())
  );
  insert_launch(&fixture, "a", "SpawnWorker", "failed_retry");
  assert_eq!(
    fixture
      .store
      .acknowledge_orca_run(("run_1", ""), at, |_, _, _| panic!("no previous launch"), &mut no_stops)
      .expect("same"),
    (OrcaRunBinding::Unchanged, Vec::new())
  );
  assert_eq!(statuses(&fixture)[0].1, "failed_retry", "a retry within the same run is not abandoned");
  assert!(audits(&fixture).is_empty());
}

/// 未確定のうち一件でも照合できなければ、先に照合できた行を含めてすべて保留する。
#[test]
fn an_unidentified_run_or_worker_leaves_all_launches_and_audits_untouched() {
  let mut fixture = Fixture::new();
  insert_launch(&fixture, "a", "SpawnWorker", "in_flight");
  insert_launch(&fixture, "b", "ResumeWorker", "failed_retry");
  let before = statuses(&fixture);
  let result = fixture.store.acknowledge_orca_run(
    ("run_1", ""),
    TimestampSecs::new(10),
    |old, order, _| {
      assert_eq!(old, None);
      if order.launch.resume {
        Err(StoreError::RecoveryHeld("unknown worker".into()))
      } else {
        Ok(LaunchReconciliation::NotStarted(None))
      }
    },
    &mut no_stops,
  );
  assert!(matches!(result, Err(StoreError::RecoveryHeld(_))));
  assert_eq!(statuses(&fixture), before);
  assert!(audits(&fixture).is_empty());
  assert_eq!(
    meta(&fixture),
    StoredMeta { orca_run_id: None, open_launches: 2, open_interrupts: 0, identified_stops: 0 }
  );
}

#[test]
fn a_confirmed_prior_start_keeps_its_gate_receipt_pending_across_a_run_change() {
  let mut fixture = Fixture::new();
  fixture.store.bind_orca_run("run_before").expect("bind");
  insert_launch(&fixture, "a", "SpawnWorker", "in_flight");
  fixture
    .raw()
    .execute("UPDATE outbox_entries SET payload_json = json_set(payload_json, '$.record_start', json('true'))", [])
    .expect("gate");
  let found = worksteal_runtime::DispatchId::parse("ctx_old").expect("dispatch");
  let tree = worksteal_runtime::WorktreePath::parse(&fixture.path().with_extension("tree")).expect("tree");
  let (_, launches) = fixture
    .store
    .acknowledge_orca_run(
      ("run_after", ""),
      TimestampSecs::new(300),
      |_, _, _| Ok(LaunchReconciliation::Exited { dispatch: found.clone(), worktree: tree.clone() }),
      &mut no_stops,
    )
    .expect("confirmed exit");
  assert!(launches[0].record_start_pending);
  assert_eq!(meta(&fixture).open_launches, 1);
  let shell = fixture.store.load_shell().expect("stored");
  assert_eq!(shell.dispatches[0].dispatch.as_ref(), Some(&found));
  assert_eq!(shell.dispatches[0].worktree.as_ref(), Some(&tree));
  assert!(audits(&fixture)[0].1.contains("\"record_start_pending\":true"));
}

#[test]
fn two_run_changes_preserve_whether_the_original_response_supplied_the_dispatch() {
  for (source, expected) in
    [("GateRecordPendingDirect", "OrcaRunExitedDirect"), ("GateRecordPendingLocated", "OrcaRunExited")]
  {
    let mut fixture = Fixture::new();
    fixture.store.bind_orca_run("run_a").unwrap();
    insert_launch(&fixture, "a", "SpawnWorker", "failed_retry");
    let db = fixture.raw();
    db.execute(
      "UPDATE outbox_entries SET payload_json=json_set(payload_json,'$.record_start',json('true')),last_error_code=?1",
      [source],
    )
    .unwrap();
    db.execute("UPDATE worker_dispatches SET dispatch_id='ctx_old',worktree_path='/old/tree'", []).unwrap();
    fixture
      .store
      .acknowledge_orca_run(
        ("run_b", ""),
        TimestampSecs::new(300),
        |_, _, prior| {
          Ok(LaunchReconciliation::Exited {
            dispatch: prior.dispatch.clone().unwrap(),
            worktree: prior.worktree.clone().unwrap(),
          })
        },
        &mut no_stops,
      )
      .unwrap();
    fixture
      .store
      .acknowledge_orca_run(
        ("run_c", ""),
        TimestampSecs::new(301),
        |_, _, _| panic!("already reconciled"),
        &mut no_stops,
      )
      .unwrap();
    let (_, shell) = ReadOnlySnapshot::load(&fixture.path()).unwrap();
    assert_eq!(shell.outbox[0].last_error.as_deref(), Some(expected));
    assert_eq!(shell.dispatches[0].dispatch.as_ref().unwrap().as_str(), "ctx_old");
  }
}

#[test]
fn a_verified_empty_attempt_preserves_the_previous_owner_and_both_history_rows() {
  let mut fixture = Fixture::new();
  fixture.store.bind_orca_run("run_before").expect("bind");
  insert_launch(&fixture, "b", "SpawnWorker", "failed_retry");
  fixture
    .raw()
    .execute(
      "INSERT INTO worker_dispatches(repo_id,worker_id,epoch,task_key,dispatch_id,worktree_path,started_at)
     SELECT repo_id,'old-worker',1,task_key,'ctx_earlier','/old/tree',0 FROM worker_dispatches WHERE epoch=2",
      [],
    )
    .expect("earlier owner");
  fixture
    .store
    .acknowledge_orca_run(
      ("run_after", ""),
      TimestampSecs::new(500),
      |_, _, prior| {
        assert_eq!(prior.epoch.get(), 2);
        Ok(LaunchReconciliation::NotStarted(None))
      },
      &mut no_stops,
    )
    .expect("absent");
  let shell = fixture.store.load_shell().expect("hydrate");
  let [owner] = shell.dispatches.as_slice() else { panic!("one earlier owner") };
  assert_eq!(owner.dispatch.as_ref().expect("dispatch").as_str(), "ctx_earlier");
  assert_eq!(
    fixture.raw().query_row("SELECT count(*) FROM worker_dispatches", [], |r| r.get::<_, i64>(0)).expect("history"),
    2
  );
}

#[test]
fn acknowledge_orca_run_rolls_back_all_stops_when_one_cannot_be_identified() {
  let mut fixture = Fixture::new();
  fixture.store.bind_orca_run("run_1").expect("bind");
  let db = fixture.raw();
  for (i, key) in ["stop_1", "stop_2"].into_iter().enumerate() {
    let epoch = i64::try_from(i + 1).expect("epoch");
    let task = format!("{}{:02}", &TASK[..24], epoch);
    let payload = serde_json::json!({
      "type": "Interrupt",
      "channel": null,
      "target_bot": null,
      "worker_id": "w-1",
      "task_ulid": task,
      "stale_epoch": epoch,
      "dispatch_id": null,
      "lookup_run": "run_1"
    });
    db.execute(
      "INSERT INTO outbox_entries (idempotency_key,commit_seq,effect_index,repo_id,task_key,epoch,effect_type,payload_json,status,attempt,next_at,created_at)
       VALUES (?1,0,?2,'o/r',?3,?4,'InterruptWorker',?5,'pending',0,NULL,0)",
      params![key, epoch, task, epoch, payload.to_string()],
    )
    .expect("interrupt row");
  }
  assert_eq!(meta(&fixture).open_interrupts, 2);
  let before = statuses(&fixture);
  let mut seen = 0_u32;
  let err = fixture
    .store
    .acknowledge_orca_run(
      ("run_2", ""),
      TimestampSecs::new(100),
      |_, _, _| panic!("no open launch"),
      &mut |run, _, _| {
        assert_eq!(run, "run_1");
        seen += 1;
        if seen == 1 {
          Ok(StopReconciliation::Identified(worksteal_runtime::DispatchId::parse("ctx_1").expect("d")))
        } else {
          Err(StoreError::RecoveryHeld("second stop unconfirmed".into()))
        }
      },
    )
    .expect_err("must roll back");
  assert!(matches!(err, StoreError::RecoveryHeld(_)));
  assert_eq!(statuses(&fixture), before);
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_1"));
  assert_eq!(meta(&fixture).open_interrupts, 2);
  assert_eq!(meta(&fixture).identified_stops, 0);
}

#[test]
fn confirm_not_started_is_idempotent_has_dry_run_and_rejects_recorded_dispatch() {
  let mut fixture = Fixture::new();
  insert_launch(&fixture, "a", "SpawnWorker", "failed_retry");
  let key = worksteal_runtime::IdempotencyKey::parse("a").expect("key");
  let preview = ReadOnlySnapshot::preview_confirm_not_started(&fixture.path(), &key).expect("preview");
  assert!(preview.dry_run && !preview.already_confirmed);
  assert_eq!(statuses(&fixture)[0].1, "failed_retry");

  let first = fixture.store.confirm_not_started(&key, TimestampSecs::new(50)).expect("confirm");
  assert!(!first.dry_run && !first.already_confirmed);
  assert_eq!(statuses(&fixture)[0].1, "dead_letter");
  assert_eq!(statuses(&fixture)[0].2.as_deref(), Some(worksteal_runtime::OPERATOR_CONFIRMED_NOT_STARTED));

  let second = fixture.store.confirm_not_started(&key, TimestampSecs::new(51)).expect("idempotent");
  assert!(second.already_confirmed);

  insert_launch(&fixture, "b", "SpawnWorker", "failed_retry");
  fixture.raw().execute("UPDATE worker_dispatches SET dispatch_id = 'ctx_known' WHERE epoch = 2", []).expect("known");
  let key_b = worksteal_runtime::IdempotencyKey::parse("b").expect("key b");
  assert!(matches!(
    fixture.store.confirm_not_started(&key_b, TimestampSecs::new(52)),
    Err(StoreError::RecoveryHeld(_))
  ));
}

#[test]
fn handover_rejection_excludes_only_a_confirmed_empty_reservation() {
  for (status, code, dispatch, path, expected) in [
    ("superseded", "HandoverRejectedBeforeStart", None, None, 1),
    ("superseded", "HandoverRejectedBeforeStart", None, Some("/prepared"), 1),
    ("dead_letter", "operator_confirmed_not_started", None, None, 1),
    ("dead_letter", "operator_confirmed_not_started", None, Some("/prepared"), 2),
    ("failed_retry", "StoppedBeforeStart", None, Some("/prepared"), 1),
    ("failed_retry", "OrcaSendMayHaveStarted", None, Some("/prepared"), 2),
    ("superseded", "Unavailable", None, None, 2),
    ("failed_retry", "OrcaStartUnconfirmed", None, Some("/new"), 2),
    ("superseded", "HandoverRejectedBeforeStart", Some("ctx_started"), Some("/new"), 2),
  ] {
    let fixture = Fixture::new();
    insert_launch(&fixture, "b", "ResumeWorker", status);
    let db = fixture.raw();
    db.execute(
      "INSERT INTO worker_dispatches(repo_id,worker_id,epoch,task_key,dispatch_id,worktree_path,started_at)
       SELECT repo_id,'old-worker',1,task_key,'ctx_earlier','/old/tree',0 FROM worker_dispatches WHERE epoch=2",
      [],
    )
    .unwrap();
    db.execute("UPDATE worker_dispatches SET dispatch_id=?1,worktree_path=?2 WHERE epoch=2", params![dispatch, path])
      .unwrap();
    db.execute("UPDATE outbox_entries SET last_error_code=?1", [code]).unwrap();
    let (_, shell) = ReadOnlySnapshot::load(&fixture.path()).unwrap();
    assert_eq!(shell.dispatches[0].epoch.get(), expected);
    assert_eq!(db.query_row("SELECT count(*) FROM worker_dispatches", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
  }
}

#[test]
fn missing_owner_index_is_refused_without_modifying_the_database() {
  let fixture = Fixture::new();
  insert_launch(&fixture, "a", "SpawnWorker", "delivered");
  insert_launch(&fixture, "b", "ResumeWorker", "delivered");
  let path = fixture.path();
  let db = fixture.raw();
  insert_launch(&fixture, "c", "NotifyLieutenant", "pending");
  db.execute("UPDATE outbox_entries SET payload_json=json_set(payload_json,'$.notice.kind','StopUnconfirmed','$.notice.dispatch_id','ctx_old') WHERE idempotency_key='c'", []).unwrap();
  db.execute("INSERT INTO outbox_entries (idempotency_key,commit_seq,effect_index,repo_id,task_key,epoch,effect_type,payload_json,status,attempt,next_at,created_at)
    SELECT 'interrupt',0,3,repo_id,task_key,epoch,'InterruptWorker',json_object('type','Interrupt','worker_id','w-1','task_ulid',task_key,'stale_epoch',epoch,'dispatch_id','ctx_old','lookup_run','run_old'),'failed_retry',1,10,0 FROM outbox_entries WHERE idempotency_key='b'", []).unwrap();
  let shell = fixture.store.load_shell().unwrap();
  assert_eq!(shell.dispatches.len(), 2);
  assert_eq!(shell.outbox.len(), 2);
  assert_eq!(SqliteStore::open(&path, 1000).unwrap().load_shell().unwrap(), shell);
  drop(db);
  drop(fixture.store);
  let db = rusqlite::Connection::open(&path).unwrap();
  db.execute_batch("DROP INDEX outbox_entries_owner; PRAGMA journal_mode=DELETE").unwrap();
  drop(db);
  let before = std::fs::read(&path).unwrap();
  assert!(matches!(ReadOnlySnapshot::inspect(&path), Err(StoreError::SchemaMismatch)));
  assert!(matches!(ReadOnlySnapshot::load(&path), Err(StoreError::SchemaMismatch)));
  assert!(matches!(SqliteStore::open(&path, 1000), Err(StoreError::SchemaMismatch)));
  assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn acknowledge_orca_run_rejects_mismatched_config_hash_when_only_open_interrupts_exist() {
  let mut fixture = Fixture::new();
  let db = fixture.raw();
  db.execute("UPDATE scheduler_meta SET orca_run_id = 'run_old', config_hash = 'expected_hash' WHERE id = 1", [])
    .unwrap();
  db.execute(
    "INSERT INTO outbox_entries (idempotency_key,commit_seq,effect_index,repo_id,task_key,epoch,effect_type,payload_json,status,attempt,next_at,created_at)
     VALUES ('interrupt:acme/alpha:01ARZ3NDEKTSV4RRFFQ69G5FAV:1',0,0,'acme/alpha','01ARZ3NDEKTSV4RRFFQ69G5FAV',1,'InterruptWorker',
             json_object('type','Interrupt','worker_id','w-1','task_ulid','01ARZ3NDEKTSV4RRFFQ69G5FAV','stale_epoch',1,'dispatch_id',null,'lookup_run',null),
             'pending',0,0,0)",
    [],
  )
  .unwrap();
  let err = fixture
    .store
    .acknowledge_orca_run(
      ("run_new", "wrong_hash"),
      TimestampSecs::new(100),
      |_, _, _| Err(StoreError::RecoveryHeld("no open launches".into())),
      &mut no_stops,
    )
    .expect_err("must reject mismatched config hash when open interrupts exist");
  assert!(matches!(err, StoreError::RecoveryHeld(_)), "{err:?}");
}
