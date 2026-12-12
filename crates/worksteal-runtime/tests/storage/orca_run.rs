//! REV46-006：`scheduler_meta.orca_run_id` の記録と、起動時の Run の照合。

use rusqlite::params;
use worksteal_domain::TimestampSecs;
use worksteal_runtime::{AcknowledgedLaunch, OrcaRunBinding, ReadOnlySnapshot, SqliteStore, StoredMeta};

use crate::support::Fixture;

fn insert_launch(fixture: &Fixture, key: &str, effect: &str, status: &str) {
  fixture
    .raw()
    .execute(
      "INSERT INTO outbox_entries (idempotency_key, commit_seq, effect_index, effect_type, payload_json, status,
         attempt, created_at) VALUES (?1, 0, (SELECT count(*) FROM outbox_entries), ?2, '{}', ?3, 0, 0)",
      params![key, effect, status],
    )
    .expect("outbox row");
}

fn meta(fixture: &Fixture) -> StoredMeta {
  ReadOnlySnapshot::inspect(&fixture.path()).expect("inspect")
}

#[test]
fn the_first_run_is_recorded_and_a_repeat_is_unchanged() {
  let mut fixture = Fixture::new();
  assert_eq!(meta(&fixture), StoredMeta { orca_run_id: None, open_launches: 0 });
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
  assert_eq!(meta(&fixture), StoredMeta { orca_run_id: Some("run_1".into()), open_launches: 2 });
  assert_eq!(fixture.store.bind_orca_run("run_2").expect("bind"), OrcaRunBinding::Refused);
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_1"), "a refusal writes nothing");
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Unchanged);
  fixture.raw().execute("UPDATE outbox_entries SET status = 'delivered'", []).expect("settle");
  assert_eq!(fixture.store.bind_orca_run("run_2").expect("bind"), OrcaRunBinding::Recorded);
  assert_eq!(meta(&fixture).orca_run_id.as_deref(), Some("run_2"));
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
fn launches_that_were_never_delivered_do_not_block_a_changed_run() {
  let mut fixture = Fixture::new();
  assert_eq!(fixture.store.bind_orca_run("run_1").expect("bind"), OrcaRunBinding::Recorded);
  insert_launch(&fixture, "a", "SpawnWorker", "pending");
  insert_launch(&fixture, "b", "ResumeWorker", "pending");
  assert_eq!(meta(&fixture).open_launches, 0, "pending launches carry no idempotency mark in the old run");
  assert_eq!(fixture.store.bind_orca_run("run_2").expect("bind"), OrcaRunBinding::Recorded);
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
  fixture
    .raw()
    .execute(
      "UPDATE outbox_entries SET repo_id = 'o/r', task_key = '01ARZ3NDEKTSV4RRFFQ69G5FAV', epoch = 4, attempt = 2
         WHERE idempotency_key = 'b'",
      [],
    )
    .expect("label b");

  let (binding, acknowledged) = fixture.store.acknowledge_orca_run("run_2", at).expect("acknowledge");
  assert_eq!(binding, OrcaRunBinding::Refused);
  assert_eq!(
    acknowledged,
    vec![
      AcknowledgedLaunch {
        repo: None,
        task: None,
        epoch: None,
        effect_type: "SpawnWorker".into(),
        previous_status: "in_flight".into(),
        attempts: 0,
      },
      AcknowledgedLaunch {
        repo: Some("o/r".into()),
        task: Some("01ARZ3NDEKTSV4RRFFQ69G5FAV".into()),
        epoch: Some(4),
        effect_type: "ResumeWorker".into(),
        previous_status: "failed_retry".into(),
        attempts: 2,
      },
    ]
  );
  let acknowledged_code = Some("OrcaRunAcknowledged".to_string());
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
  assert_eq!(rows[1].0.as_deref(), Some("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
  for needle in ["\"from\":\"failed_retry\"", "\"previous_orca_run_id\":\"run_1\"", "\"orca_run_id\":\"run_2\""] {
    assert!(rows[1].1.contains(needle), "{needle} in {}", rows[1].1);
  }
  assert_eq!(meta(&fixture), StoredMeta { orca_run_id: Some("run_2".into()), open_launches: 0 });

  let before = statuses(&fixture);
  assert_eq!(fixture.store.acknowledge_orca_run("run_2", at).expect("again"), (OrcaRunBinding::Unchanged, Vec::new()));
  assert_eq!((statuses(&fixture), audits(&fixture).len()), (before, 2), "a repeat changes nothing");
  assert_eq!(fixture.store.bind_orca_run("run_2").expect("bind"), OrcaRunBinding::Unchanged);
}

#[test]
fn acknowledging_the_same_run_keeps_its_retries_and_an_unrecorded_run_is_recorded() {
  let mut fixture = Fixture::new();
  let at = TimestampSecs::new(1_800_000_000);
  assert_eq!(fixture.store.acknowledge_orca_run("run_1", at).expect("first"), (OrcaRunBinding::Recorded, Vec::new()));
  insert_launch(&fixture, "a", "SpawnWorker", "failed_retry");
  assert_eq!(fixture.store.acknowledge_orca_run("run_1", at).expect("same"), (OrcaRunBinding::Unchanged, Vec::new()));
  assert_eq!(statuses(&fixture)[0].1, "failed_retry", "a retry within the same run is not abandoned");
  assert!(audits(&fixture).is_empty());
}

/// RR47-003(a)：Run を一度も記録していない DB に配送を始めた起動命令が残っていれば、照合は拒否になり、
/// 確認で `dead_letter` に移して監査行（前の Run は `null`）を書き、今の Run を記録する。
#[test]
fn acknowledging_with_no_recorded_run_dead_letters_started_launches_and_records_the_run() {
  let mut fixture = Fixture::new();
  let at = TimestampSecs::new(1_800_000_000);
  insert_launch(&fixture, "a", "SpawnWorker", "in_flight");
  insert_launch(&fixture, "b", "ResumeWorker", "failed_retry");
  assert_eq!(meta(&fixture), StoredMeta { orca_run_id: None, open_launches: 2 });

  let (binding, acknowledged) = fixture.store.acknowledge_orca_run("run_1", at).expect("acknowledge");
  assert_eq!(binding, OrcaRunBinding::Refused);
  let previous: Vec<&str> = acknowledged.iter().map(|launch| launch.previous_status.as_str()).collect();
  assert_eq!(previous, ["in_flight", "failed_retry"]);
  let acknowledged_code = Some("OrcaRunAcknowledged".to_string());
  assert_eq!(
    statuses(&fixture),
    vec![
      ("a".into(), "dead_letter".into(), acknowledged_code.clone()),
      ("b".into(), "dead_letter".into(), acknowledged_code),
    ]
  );
  let rows = audits(&fixture);
  assert_eq!(rows.len(), 2);
  for (_, summary) in &rows {
    for needle in ["\"previous_orca_run_id\":null", "\"orca_run_id\":\"run_1\""] {
      assert!(summary.contains(needle), "{needle} in {summary}");
    }
  }
  assert_eq!(meta(&fixture), StoredMeta { orca_run_id: Some("run_1".into()), open_launches: 0 });
}
