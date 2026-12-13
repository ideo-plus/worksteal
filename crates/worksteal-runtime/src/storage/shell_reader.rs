//! `RuntimeCore` を再構築するための Shell 側の行を読む。

use rusqlite::Connection;
use worksteal_domain::{FencingEpoch, TimestampSecs};

use super::column_codec::{corrupt, from_sql_int, opt_time_from_sql, to_sql_int};
use super::{DispatchRecord, ShellRecords, StoreError};
use crate::outbox::decode_payload;
use crate::{DispatchId, IdempotencyKey, OutboxRecord, OutboxStatus, RepoId, TaskUlid, WorkerId, WorktreePath};

/// 監査行のうち、設定の再読込失敗を表す種類。
pub(crate) const RELOAD_REJECTED_EVENT: &str = "ConfigReloadRejected";

pub(crate) fn read_shell(connection: &Connection) -> Result<ShellRecords, StoreError> {
  let config_hash: String =
    connection.query_row("SELECT config_hash FROM scheduler_meta WHERE id = 1", [], |row| row.get(0))?;
  let failures: i64 = connection.query_row(
    "SELECT count(*) FROM audit_events WHERE event_type = ?1",
    [RELOAD_REJECTED_EVENT],
    |row| row.get(0),
  )?;
  Ok(ShellRecords {
    issue_observations: super::IssueObservation::read(connection)?,
    refetch: super::RefetchOrder::read(connection)?,
    outbox: read_open_outbox(connection)?,
    dispatches: read_latest_dispatches(connection)?,
    webhook_deliveries: read_webhooks(connection)?,
    reload_failures: from_sql_int(failures, "audit_events")?,
    config_hash,
  })
}

type OutboxColumns = (String, String, String, i64, Option<i64>, String, Option<String>);

fn read_open_outbox(connection: &Connection) -> Result<Vec<OutboxRecord>, StoreError> {
  let mut statement = connection.prepare(
    "SELECT idempotency_key, repo_id, status, attempt, next_at, payload_json, last_error_code FROM outbox_entries
       WHERE status IN ('pending', 'in_flight', 'failed_retry') ORDER BY commit_seq, effect_index",
  )?;
  let rows = statement.query_map([], |row| {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?))
  })?;
  rows.collect::<Result<Vec<OutboxColumns>, _>>()?.into_iter().map(outbox_record).collect()
}

fn outbox_record(
  (key, repo, status, attempt, next_at, json, last_error): OutboxColumns,
) -> Result<OutboxRecord, StoreError> {
  let key = IdempotencyKey::parse(&key).map_err(|_| corrupt("outbox_entries.idempotency_key", &key))?;
  let repo = RepoId::parse(&repo).map_err(|_| corrupt("outbox_entries.repo_id", &repo))?;
  let attempts = u32::try_from(attempt).map_err(|_| corrupt("outbox_entries.attempt", attempt))?;
  let next_at = opt_time_from_sql(next_at, "outbox_entries.next_at")?;
  let status =
    OutboxStatus::from_columns(&status, attempts, next_at).ok_or_else(|| corrupt("outbox_entries.status", &status))?;
  let payload = decode_payload(&key, &repo, &json)?;
  let mut record = OutboxRecord::pending(key, repo, payload);
  record.status = status;
  record.last_error = last_error;
  record.attempts = attempts;
  Ok(record)
}

pub(super) fn dead_letter_interrupt(
  connection: &Connection,
  key: &IdempotencyKey,
) -> Result<Option<OutboxRecord>, StoreError> {
  use rusqlite::OptionalExtension;
  connection
    .query_row(
      "SELECT idempotency_key, repo_id, status, attempt, next_at, payload_json, last_error_code FROM outbox_entries
       WHERE idempotency_key = ?1 AND effect_type = 'InterruptWorker' AND status = 'dead_letter'",
      [key.as_str()],
      |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?)),
    )
    .optional()?
    .map(outbox_record)
    .transpose()
}

type DispatchColumns = (String, String, i64, String, Option<String>, Option<String>, i64, Option<String>);

// 配送予約だけの世代は、未起動が確定した場合に限り担当候補から外す。
const OWNERS: &str = "WITH owners AS (
       SELECT d.*, (SELECT json_extract(o.payload_json,'$.lookup_run') FROM outbox_entries o
         WHERE o.repo_id=d.repo_id AND o.task_key=d.task_key AND o.epoch=d.epoch
           AND o.effect_type IN ('SpawnWorker','ResumeWorker')) AS lookup_run
       FROM worker_dispatches d WHERE d.dispatch_id IS NOT NULL OR NOT EXISTS (
         SELECT 1 FROM outbox_entries o WHERE o.repo_id = d.repo_id AND o.task_key = d.task_key AND o.epoch = d.epoch
           AND o.effect_type IN ('SpawnWorker', 'ResumeWorker')
           AND ((d.worktree_path IS NULL AND o.status = 'dead_letter' AND o.last_error_code = 'OrcaRunNotStarted')
             OR (d.worktree_path IS NULL AND o.status = 'dead_letter' AND o.last_error_code = 'operator_confirmed_not_started')
             OR (o.status = 'superseded' AND o.last_error_code = 'HandoverRejectedBeforeStart')
             OR o.last_error_code = 'StoppedBeforeStart')
       )
     )";

pub(super) fn latest_owner(
  connection: &Connection,
  repo: &RepoId,
  task: &TaskUlid,
) -> Result<Option<DispatchRecord>, StoreError> {
  use rusqlite::OptionalExtension;
  let sql = format!(
    "{OWNERS} SELECT repo_id, worker_id, epoch, task_key, dispatch_id, worktree_path, started_at, lookup_run
    FROM owners WHERE repo_id = ?1 AND task_key = ?2 ORDER BY epoch DESC LIMIT 1"
  );
  connection
    .query_row(&sql, [repo.as_str(), task.as_str()], dispatch_columns)
    .optional()?
    .map(dispatch_record)
    .transpose()
}

fn read_latest_dispatches(connection: &Connection) -> Result<Vec<DispatchRecord>, StoreError> {
  let sql = latest_dispatches_sql();
  let mut statement = connection.prepare(&sql)?;
  let rows = statement.query_map([], dispatch_columns)?;
  rows.collect::<Result<Vec<DispatchColumns>, _>>()?.into_iter().map(dispatch_record).collect()
}

fn dispatch_columns(row: &rusqlite::Row<'_>) -> rusqlite::Result<DispatchColumns> {
  Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?))
}

pub(super) fn previous_delivery(
  connection: &Connection,
  launch: &crate::WorkerLaunch,
) -> Result<DispatchRecord, StoreError> {
  use rusqlite::OptionalExtension;
  let fields = connection
    .query_row(
      "SELECT repo_id, worker_id, epoch, task_key, dispatch_id, worktree_path, started_at, NULL
       FROM worker_dispatches WHERE repo_id = ?1 AND worker_id = ?2 AND epoch = ?3 AND task_key = ?4",
      rusqlite::params![
        launch.repo.as_str(),
        launch.worker.as_str(),
        to_sql_int(launch.epoch.get(), "epoch")?,
        launch.task.as_str()
      ],
      dispatch_columns,
    )
    .optional()?
    .ok_or_else(|| StoreError::RecoveryHeld("dispatch history does not match the open launch".into()))?;
  dispatch_record(fields)
}

fn dispatch_record(
  (repo, worker, epoch, task, dispatch, worktree, started_at, lookup_run): DispatchColumns,
) -> Result<DispatchRecord, StoreError> {
  const TABLE: &str = "worker_dispatches";
  let epoch = FencingEpoch::new(from_sql_int(epoch, TABLE)?).map_err(|_| corrupt(TABLE, epoch))?;
  let dispatch = dispatch.map(|d| DispatchId::parse(&d).map_err(|_| corrupt(TABLE, &d))).transpose()?;
  let worktree = worktree.map(|w| WorktreePath::from_stored(&w).map_err(|_| corrupt(TABLE, &w))).transpose()?;
  Ok(DispatchRecord {
    repo: RepoId::parse(&repo).map_err(|_| corrupt(TABLE, &repo))?,
    worker: WorkerId::parse(&worker).map_err(|_| corrupt(TABLE, &worker))?,
    epoch,
    task: TaskUlid::parse(&task).map_err(|_| corrupt(TABLE, &task))?,
    dispatch,
    lookup_run,
    worktree,
    started_at: TimestampSecs::new(from_sql_int(started_at, TABLE)?),
  })
}

fn read_webhooks(connection: &Connection) -> Result<Vec<(super::WebhookKey, TimestampSecs)>, StoreError> {
  let mut statement = connection.prepare("SELECT delivery_id, received_at FROM webhook_dedup ORDER BY delivery_id")?;
  let rows = statement
    .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
    .collect::<Result<Vec<_>, _>>()?;
  rows
    .into_iter()
    .map(|(id, at)| {
      let hash = super::WebhookKey::decode(&id)?;
      Ok((hash, TimestampSecs::new(from_sql_int(at, "webhook_dedup.received_at")?)))
    })
    .collect()
}

fn latest_dispatches_sql() -> String {
  format!(
    "{OWNERS}
     SELECT d.repo_id, d.worker_id, d.epoch, d.task_key, d.dispatch_id, d.worktree_path, d.started_at, d.lookup_run
       FROM owners d
       WHERE d.epoch = (SELECT MAX(epoch) FROM owners l WHERE l.repo_id = d.repo_id AND l.task_key = d.task_key)
       ORDER BY d.repo_id, d.task_key"
  )
}

#[cfg(test)]
mod tests {
  use super::latest_dispatches_sql;
  use crate::storage::schema_ddl::SCHEMA_DDL;
  use rusqlite::Connection;

  #[test]
  fn owner_subqueries_use_the_repository_task_epoch_index() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA_DDL).unwrap();
    let explain = || {
      let sql = format!("EXPLAIN QUERY PLAN {}", latest_dispatches_sql());
      db.prepare(&sql)
        .unwrap()
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    };
    let indexed = explain();
    assert!(
      indexed.iter().any(
        |detail| detail.contains("SEARCH o USING INDEX outbox_entries_owner (repo_id=? AND task_key=? AND epoch=?)")
      ),
      "{indexed:?}"
    );
    assert!(!indexed.iter().any(|detail| detail == "SCAN o"));
    db.execute_batch("DROP INDEX outbox_entries_owner").unwrap();
    assert!(explain().iter().any(|detail| detail == "SCAN o"));
  }
}
