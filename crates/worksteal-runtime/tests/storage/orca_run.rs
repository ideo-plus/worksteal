//! REV46-006：`scheduler_meta.orca_run_id` の記録と、起動時の Run の照合。

use rusqlite::params;
use worksteal_runtime::{OrcaRunBinding, ReadOnlySnapshot, SqliteStore, StoredMeta};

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
  drop(SqliteStore::open(&fixture.path(), 1_000).expect_err("the writer refuses the drift too"));
}
