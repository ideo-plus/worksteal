//! DB 制約の負例：ドメインの整合条件を、SQLite 側でも多重に守ることを確かめる。

use rusqlite::{Connection, params};
use worksteal_runtime::{SqliteStore, StoreError};

use crate::support::Fixture;

const TASK_A: &str = "00000000000000000000000001";
const TASK_B: &str = "00000000000000000000000002";

fn insert_repo(db: &Connection, repo: &str, key: i64) {
  db.execute(
    "INSERT INTO repo_state (repo_id, repo_key, max_workers, paused) VALUES (?1, ?2, 2, 0)",
    params![repo, key],
  )
  .expect("repo");
}

fn insert_task(
  db: &Connection,
  repo: &str,
  key: &str,
  order: i64,
  state: &str,
  pr: Option<i64>,
) -> rusqlite::Result<usize> {
  db.execute(
    "INSERT INTO tasks (repo_id, task_key, task_order, state, priority_tier, excluded_locally, excluded_by_label,
       pr_number, attempts) VALUES (?1, ?2, ?3, ?4, 3, 0, 0, ?5, 0)",
    params![repo, key, order, state, pr],
  )
}

fn insert_issue(db: &Connection, repo: &str, key: &str, issue: i64, active: bool) -> rusqlite::Result<usize> {
  db.execute(
    "INSERT INTO task_issues (repo_id, task_key, issue_number, is_active) VALUES (?1, ?2, ?3, ?4)",
    params![repo, key, issue, active],
  )
}

fn insert_slot(db: &Connection, repo: &str, worker: &str, key: i64, state: &str) -> rusqlite::Result<usize> {
  db.execute(
    "INSERT INTO worker_slots (repo_id, worker_id, worker_key, slot_order, state) VALUES (?1, ?2, ?3,
       (SELECT count(*) FROM worker_slots WHERE repo_id = ?1), ?4)",
    params![repo, worker, key, state],
  )
}

fn constraint_message(result: rusqlite::Result<usize>) -> String {
  match result {
    | Err(error) => error.to_string(),
    | Ok(rows) => panic!("expected the database to reject the write, but {rows} row(s) changed"),
  }
}

#[test]
fn issue_cannot_belong_to_two_active_tasks() {
  let fixture = Fixture::new();
  let db = fixture.raw();
  insert_repo(&db, "acme/alpha", 1);
  insert_task(&db, "acme/alpha", TASK_A, 0, "Queued", None).expect("task a");
  insert_task(&db, "acme/alpha", TASK_B, 1, "Assigned", None).expect("task b");
  insert_issue(&db, "acme/alpha", TASK_A, 7, true).expect("issue a");
  assert!(constraint_message(insert_issue(&db, "acme/alpha", TASK_B, 7, true)).contains("UNIQUE"));
  db.execute("UPDATE tasks SET state = 'Completed' WHERE task_key = ?1", [TASK_A]).expect("complete a");
  insert_issue(&db, "acme/alpha", TASK_B, 7, true).expect("issue released by the completed task");
  let reactivate = db.execute("UPDATE tasks SET state = 'Queued' WHERE task_key = ?1", [TASK_A]);
  assert!(constraint_message(reactivate).contains("UNIQUE"));
}

#[test]
fn pr_cannot_link_to_two_active_tasks() {
  let fixture = Fixture::new();
  let db = fixture.raw();
  insert_repo(&db, "acme/alpha", 1);
  insert_task(&db, "acme/alpha", TASK_A, 0, "InMergeQueue", Some(5)).expect("task a");
  assert!(constraint_message(insert_task(&db, "acme/alpha", TASK_B, 1, "Queued", Some(5))).contains("UNIQUE"));
  insert_task(&db, "acme/alpha", TASK_B, 1, "Completed", Some(5)).expect("completed task may keep its PR");
}

#[test]
fn next_epoch_cannot_regress() {
  let fixture = Fixture::new();
  let db = fixture.raw();
  db.execute("UPDATE scheduler_meta SET next_epoch = 10", []).expect("advance");
  let regress = db.execute("UPDATE scheduler_meta SET next_epoch = 9", []);
  assert!(constraint_message(regress).contains("next_epoch regression"));
}

#[test]
fn lease_epoch_must_stay_below_next_epoch() {
  let fixture = Fixture::new();
  let db = fixture.raw();
  db.execute("UPDATE scheduler_meta SET next_epoch = 5", []).expect("advance");
  insert_repo(&db, "acme/alpha", 1);
  insert_slot(&db, "acme/alpha", "w-1", 1, "Busy").expect("slot");
  insert_task(&db, "acme/alpha", TASK_A, 0, "Assigned", None).expect("task");
  let insert_lease = |epoch: i64| {
    db.execute(
      "INSERT INTO leases (repo_id, task_key, worker_id, epoch, effective_activity_at) VALUES ('acme/alpha', ?1, 'w-1', ?2, 0)",
      params![TASK_A, epoch],
    )
  };
  assert!(constraint_message(insert_lease(5)).contains("lease epoch must be < next_epoch"));
  assert!(constraint_message(insert_lease(6)).contains("lease epoch must be < next_epoch"));
  insert_lease(4).expect("epoch below next_epoch");
  let bump = db.execute("UPDATE leases SET epoch = 5", []);
  assert!(constraint_message(bump).contains("lease epoch must be < next_epoch"));
}

#[test]
fn worker_key_is_unique_across_pools() {
  let fixture = Fixture::new();
  let db = fixture.raw();
  insert_repo(&db, "acme/alpha", 1);
  insert_repo(&db, "acme/beta", 2);
  insert_slot(&db, "acme/alpha", "w-1", 7, "Idle").expect("slot");
  assert!(constraint_message(insert_slot(&db, "acme/beta", "w-2", 7, "Idle")).contains("UNIQUE"));
}

#[test]
fn task_issue_activity_must_match_task_state() {
  let fixture = Fixture::new();
  let db = fixture.raw();
  insert_repo(&db, "acme/alpha", 1);
  insert_task(&db, "acme/alpha", TASK_A, 0, "Queued", None).expect("active task");
  insert_task(&db, "acme/alpha", TASK_B, 1, "Completed", None).expect("completed task");
  assert!(constraint_message(insert_issue(&db, "acme/alpha", TASK_A, 1, false)).contains("is_active mismatch"));
  assert!(constraint_message(insert_issue(&db, "acme/alpha", TASK_B, 2, true)).contains("is_active mismatch"));
  insert_issue(&db, "acme/alpha", TASK_A, 1, true).expect("consistent");
  let flip = db.execute("UPDATE task_issues SET is_active = 0 WHERE task_key = ?1", [TASK_A]);
  assert!(constraint_message(flip).contains("is_active mismatch"));
  db.execute("UPDATE tasks SET state = 'Completed' WHERE task_key = ?1", [TASK_A]).expect("complete");
  let active: bool = db
    .query_row("SELECT is_active FROM task_issues WHERE task_key = ?1", [TASK_A], |row| row.get(0))
    .expect("synced row");
  assert!(!active, "tasks_sync_issue_activity must clear is_active on completion");
}

/// 非アクティブな行を `task_key` の付け替えでアクティブなタスクへ移しても、`is_active` の不一致は通らない。
#[test]
fn moving_an_issue_row_to_another_task_rechecks_activity() {
  const TASK_C: &str = "00000000000000000000000003";
  let fixture = Fixture::new();
  let db = fixture.raw();
  insert_repo(&db, "acme/alpha", 1);
  insert_task(&db, "acme/alpha", TASK_A, 0, "Queued", None).expect("active task");
  insert_task(&db, "acme/alpha", TASK_B, 1, "Completed", None).expect("completed task");
  insert_task(&db, "acme/alpha", TASK_C, 2, "Completed", None).expect("another completed task");
  insert_issue(&db, "acme/alpha", TASK_B, 5, false).expect("inactive row");
  let to_active = db.execute("UPDATE task_issues SET task_key = ?1 WHERE task_key = ?2", [TASK_A, TASK_B]);
  assert!(constraint_message(to_active).contains("is_active mismatch"));
  let to_completed = db.execute("UPDATE task_issues SET task_key = ?1 WHERE task_key = ?2", [TASK_C, TASK_B]);
  assert_eq!(to_completed.expect("completed to completed keeps is_active consistent"), 1);
}

#[test]
fn store_rejects_foreign_and_drifted_databases() {
  let dir = tempfile::tempdir().expect("tempdir");
  let foreign = dir.path().join("foreign.db");
  Connection::open(&foreign).expect("open").execute_batch("CREATE TABLE notes (body TEXT);").expect("foreign schema");
  assert!(matches!(
    SqliteStore::open(&foreign, 1_000),
    Err(StoreError::ForeignDatabase { application_id: 0, user_version: 0 })
  ));
  // 拒否した DB は何も書き換えない（WAL に変えない、`-wal` ファイルも作らない）。
  let journal: String =
    Connection::open(&foreign).expect("open").query_row("PRAGMA journal_mode", [], |row| row.get(0)).expect("mode");
  assert_eq!(journal, "delete");
  assert!(!dir.path().join("foreign.db-wal").exists());

  let fixture = Fixture::new();
  fixture.raw().execute_batch("CREATE TABLE extra (x INTEGER);").expect("drift");
  let reopened = SqliteStore::open(&fixture.path(), 1_000);
  assert!(matches!(reopened, Err(StoreError::SchemaMismatch)));
  assert_eq!(reopened.map(|_| ()).map_err(|e| e.exit_code()), Err(3));

  let journal: String = fixture.raw().query_row("PRAGMA journal_mode", [], |row| row.get(0)).expect("journal mode");
  assert_eq!(journal, "wal");
}

#[test]
fn store_creates_private_parent_directory_and_enforces_pragmas() {
  let fixture = Fixture::new();
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt;
    let parent = fixture.path().parent().expect("parent").to_path_buf();
    let mode = std::fs::metadata(&parent).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
  }
  // 接続ごとの PRAGMA は、ストア自身の接続で実値を読む（FULL = 2、ON = 1、OFF = 0）。
  let pragmas = fixture.store.connection_pragmas().expect("pragmas");
  assert_eq!(pragmas, [("synchronous", 2), ("foreign_keys", 1), ("trusted_schema", 0)]);
  let db = fixture.raw();
  let journal: String = db.query_row("PRAGMA journal_mode", [], |row| row.get(0)).expect("journal mode");
  assert_eq!(journal, "wal");
  let config_hash: String =
    db.query_row("SELECT config_hash FROM scheduler_meta", [], |row| row.get(0)).expect("config hash");
  assert_eq!(config_hash, "");
}

/// REV37-009：`worker_dispatches` の DDL を変えた版より前（`user_version = 1`）の DB は、起動時に `ForeignDatabase` で拒否する。
#[test]
fn version_one_database_is_rejected_at_startup() {
  let fixture = Fixture::new();
  let path = fixture.path();
  drop(fixture.store);
  Connection::open(&path).expect("open").pragma_update(None, "user_version", 1).expect("downgrade");
  assert!(matches!(SqliteStore::open(&path, 1_000), Err(StoreError::ForeignDatabase { user_version: 1, .. })));
  assert!(matches!(
    worksteal_runtime::ReadOnlySnapshot::load(&path),
    Err(StoreError::ForeignDatabase { user_version: 1, .. })
  ));
}

#[test]
fn populated_version_six_is_rejected_before_initialization() {
  let fixture = Fixture::new();
  let path = fixture.path();
  drop(fixture.store);
  let db = Connection::open(&path).unwrap();
  // 版6→7で変わった唯一の表を版6のDDLで構成し、実際に未完了の配送を保存する。
  db.execute_batch(
    "PRAGMA journal_mode=DELETE; BEGIN; DROP TABLE webhook_refetch;
CREATE TABLE webhook_refetch (
  delivery_id TEXT PRIMARY KEY REFERENCES webhook_dedup(delivery_id),
  generation INTEGER NOT NULL CHECK (generation > 0),
  received_seq INTEGER NOT NULL CHECK (received_seq > 0 AND received_seq <= generation),
  required_at INTEGER NOT NULL,
  repo TEXT NOT NULL,
  task TEXT,
  pr INTEGER,
  issues TEXT NOT NULL,
  covered_issues TEXT NOT NULL,
  covered_pr INTEGER NOT NULL CHECK (covered_pr IN (0,1)),
  issue_required_at TEXT NOT NULL
) STRICT;
  PRAGMA user_version=6;
  INSERT INTO webhook_dedup VALUES ('acme/alpha:0000000000000002',80,'fixture');
  UPDATE scheduler_meta SET commit_seq=41;
  ",
  )
  .unwrap();
  insert_repo(&db, "acme/alpha", 1);
  insert_task(&db, "acme/alpha", TASK_A, 0, "Queued", Some(42)).unwrap();
  insert_issue(&db, "acme/alpha", TASK_A, 7, true).unwrap();
  db.execute("INSERT INTO webhook_refetch VALUES ('acme/alpha:0000000000000002',1,1,80,'acme/alpha',?1,42,'[7]','[7]',1,'[[80,70]]')",[TASK_A]).unwrap();
  db.execute_batch("COMMIT").unwrap();
  drop(db);
  assert!(matches!(
    SqliteStore::open(&path, 1000),
    Err(StoreError::ForeignDatabase { application_id: 0x57535431, user_version: 6 })
  ));
  assert!(matches!(
    worksteal_runtime::ReadOnlySnapshot::load(&path),
    Err(StoreError::ForeignDatabase { user_version: 6, .. })
  ));
  let db = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
  let stored: (i64,String,i64,String,i64)=db.query_row("SELECT (SELECT user_version FROM pragma_user_version), (SELECT journal_mode FROM pragma_journal_mode), (SELECT commit_seq FROM scheduler_meta), task, covered_pr FROM webhook_refetch",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
  assert_eq!(stored, (6, "delete".into(), 41, TASK_A.into(), 1));
}

#[test]
fn version_seven_pending_receipt_without_transfer_history_is_rejected() {
  let fixture = Fixture::new();
  let path = fixture.path();
  drop(fixture.store);
  let db = Connection::open(&path).unwrap();
  db.execute_batch("BEGIN;
    ALTER TABLE webhook_refetch DROP COLUMN reassigned_issues;
    PRAGMA user_version=7;
    INSERT INTO webhook_dedup VALUES ('acme/alpha:0000000000000002',80,'fixture');
    INSERT INTO webhook_refetch VALUES ('acme/alpha:0000000000000002',1,1,80,'acme/alpha',NULL,NULL,'[7]','[]',NULL,'[[80,0]]','[null]');
    COMMIT;").unwrap();
  drop(db);
  assert!(matches!(SqliteStore::open(&path, 1000), Err(StoreError::ForeignDatabase { user_version: 7, .. })));
  assert!(matches!(
    worksteal_runtime::ReadOnlySnapshot::load(&path),
    Err(StoreError::ForeignDatabase { user_version: 7, .. })
  ));
  let db = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
  assert_eq!(db.query_row("SELECT issues FROM webhook_refetch", [], |r| r.get::<_, String>(0)).unwrap(), "[7]");
}
