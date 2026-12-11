//! 全表を読み、`HydrationInput` を組む。値域外の値は破損として拒否する。

use rusqlite::types::FromSql;
use rusqlite::{Connection, OptionalExtension, Row};
use worksteal_domain::{AttemptCount, FencingEpoch, IssueNumber, MaxWorkers, PrNumber, RepoKey, TaskKey, WorkerKey};

use super::column_codec::{
  corrupt, from_sql_int, opt_time_from_sql, parse_observed, parse_priority, parse_slot_state, parse_task_key,
  parse_task_state,
};
use super::{HydrationInput, LeaseRecord, PoolRecord, SlotRecord, StoreBinding, StoreError, TaskRecord};
use crate::{RepoId, WorkerId};

pub(crate) fn read_all(connection: &Connection, binding: StoreBinding) -> Result<HydrationInput, StoreError> {
  let (next_epoch, global_paused, commit_seq) = read_meta(connection)?;
  let mut statement =
    connection.prepare("SELECT repo_id, repo_key, max_workers, paused FROM repo_state ORDER BY repo_key")?;
  let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
  let pools = rows
    .collect::<Result<Vec<(String, i64, i64, bool)>, _>>()?
    .into_iter()
    .map(|row| read_pool(connection, row))
    .collect::<Result<Vec<_>, _>>()?;
  Ok(HydrationInput { next_epoch, global_paused, commit_seq, pools, binding })
}

fn read_meta(connection: &Connection) -> Result<(FencingEpoch, bool, u64), StoreError> {
  let (next_epoch, global_paused, commit_seq): (i64, bool, i64) = connection
    .query_row("SELECT next_epoch, global_paused, commit_seq FROM scheduler_meta WHERE id = 1", [], |row| {
      Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
    .optional()?
    .ok_or_else(|| corrupt("scheduler_meta.id", "missing row 1"))?;
  let epoch = FencingEpoch::new(from_sql_int(next_epoch, "scheduler_meta.next_epoch")?)
    .map_err(|_| corrupt("scheduler_meta.next_epoch", next_epoch))?;
  Ok((epoch, global_paused, from_sql_int(commit_seq, "scheduler_meta.commit_seq")?))
}

fn read_pool(
  connection: &Connection,
  (repo, key, max_workers, paused): (String, i64, i64, bool),
) -> Result<PoolRecord, StoreError> {
  let repo_id = RepoId::parse(&repo).map_err(|_| corrupt("repo_state.repo_id", &repo))?;
  let repo_key =
    u32::try_from(key).ok().and_then(|k| RepoKey::new(k).ok()).ok_or_else(|| corrupt("repo_state.repo_key", key))?;
  let max_workers = u16::try_from(max_workers)
    .ok()
    .and_then(|m| MaxWorkers::new(m).ok())
    .ok_or_else(|| corrupt("repo_state.max_workers", max_workers))?;
  let slots = read_slots(connection, &repo)?;
  let global_queue = read_keys(
    connection,
    "SELECT task_key FROM global_queue_entries WHERE repo_id = ?1 ORDER BY seq",
    &[&repo],
    "global_queue_entries.task_key",
  )?;
  let tasks = read_tasks(connection, &repo, &slots)?;
  Ok(PoolRecord { repo_id, repo_key, max_workers, paused, slots, global_queue, tasks })
}

fn read_keys(
  connection: &Connection,
  sql: &str,
  params: &[&dyn rusqlite::ToSql],
  column: &'static str,
) -> Result<Vec<TaskKey>, StoreError> {
  let mut statement = connection.prepare_cached(sql)?;
  let texts = statement.query_map(params, |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
  texts.iter().map(|text| parse_task_key(text, column)).collect()
}

fn read_issues(
  connection: &Connection,
  table: &'static str,
  repo: &str,
  task: &str,
) -> Result<Vec<IssueNumber>, StoreError> {
  let sql = format!("SELECT issue_number FROM {table} WHERE repo_id = ?1 AND task_key = ?2 ORDER BY issue_number");
  let mut statement = connection.prepare_cached(&sql)?;
  let raw = statement.query_map([repo, task], |row| row.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
  raw
    .into_iter()
    .map(|n| from_sql_int(n, table).and_then(|n| IssueNumber::new(n).map_err(|_| corrupt(table, n))))
    .collect()
}

fn read_slots(connection: &Connection, repo: &str) -> Result<Vec<SlotRecord>, StoreError> {
  let mut statement = connection.prepare_cached(
    "SELECT worker_id, worker_key, state, current_task FROM worker_slots WHERE repo_id = ?1 ORDER BY slot_order",
  )?;
  let rows = statement
    .query_map([repo], |row| {
      Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?))
    })?
    .collect::<Result<Vec<_>, _>>()?;
  rows
    .into_iter()
    .map(|(worker, key, state, current)| {
      let worker_id = WorkerId::parse(&worker).map_err(|_| corrupt("worker_slots.worker_id", &worker))?;
      let worker_key = u32::try_from(key)
        .ok()
        .and_then(|k| WorkerKey::new(k).ok())
        .ok_or_else(|| corrupt("worker_slots.worker_key", key))?;
      let local_deque = read_keys(
        connection,
        "SELECT task_key FROM local_deques WHERE repo_id = ?1 AND worker_id = ?2 ORDER BY seq",
        &[&repo, &worker],
        "local_deques.task_key",
      )?;
      Ok(SlotRecord {
        worker_id,
        worker_key,
        state: parse_slot_state(&state)?,
        current_task: current.map(|text| parse_task_key(&text, "worker_slots.current_task")).transpose()?,
        local_deque,
      })
    })
    .collect()
}

/// `tasks` の 1 行（時刻の 5 列は `TIME_COLUMNS` の順に `times` へ入れる）。
struct TaskRow {
  key: String,
  state: String,
  observed: Option<String>,
  parent_issue: Option<i64>,
  priority: i64,
  override_priority: Option<i64>,
  pr_number: Option<i64>,
  attempts: i64,
  flags: [bool; 3],
  times: [Option<i64>; 5],
}

const TIME_COLUMNS: [&str; 5] = [
  "tasks.pr_updated_at",
  "tasks.pr_merged_at",
  "tasks.next_retry_at",
  "tasks.last_webhook_observed_at",
  "tasks.last_github_updated_at",
];

fn read_tasks(connection: &Connection, repo: &str, slots: &[SlotRecord]) -> Result<Vec<TaskRecord>, StoreError> {
  let mut statement = connection.prepare_cached(
    "SELECT task_key, state, last_observed_github_state, parent_issue, priority_tier, override_priority, pr_number,
       attempts, excluded_locally, excluded_by_label, unclosed_issue_notified,
       pr_updated_at, pr_merged_at, next_retry_at, last_webhook_observed_at, last_github_updated_at
     FROM tasks WHERE repo_id = ?1 ORDER BY task_order",
  )?;
  let rows = statement.query_map([repo], task_row)?.collect::<Result<Vec<_>, _>>()?;
  rows.into_iter().map(|row| task_record(connection, repo, slots, row)).collect()
}

fn task_row(row: &Row<'_>) -> rusqlite::Result<TaskRow> {
  Ok(TaskRow {
    key: row.get(0)?,
    state: row.get(1)?,
    observed: row.get(2)?,
    parent_issue: row.get(3)?,
    priority: row.get(4)?,
    override_priority: row.get(5)?,
    pr_number: row.get(6)?,
    attempts: row.get(7)?,
    flags: columns(row, 8)?,
    times: columns(row, 11)?,
  })
}

/// `start` から連続する `N` 列を同じ型で読む。
fn columns<T: FromSql + Default + Copy, const N: usize>(row: &Row<'_>, start: usize) -> rusqlite::Result<[T; N]> {
  let mut out = [T::default(); N];
  for (offset, slot) in out.iter_mut().enumerate() {
    *slot = row.get(start + offset)?;
  }
  Ok(out)
}

fn task_record(
  connection: &Connection,
  repo: &str,
  slots: &[SlotRecord],
  row: TaskRow,
) -> Result<TaskRecord, StoreError> {
  let mut times = [None; 5];
  for (slot, (raw, column)) in times.iter_mut().zip(row.times.into_iter().zip(TIME_COLUMNS)) {
    *slot = opt_time_from_sql(raw, column)?;
  }
  let [pr_updated_at, pr_merged_at, next_retry_at, last_webhook_observed_at, last_github_updated_at] = times;
  let [excluded_locally, excluded_by_label, unclosed_issue_notified] = row.flags;
  let (parent_issue, pr_number, attempts) = numbers(&row)?;
  Ok(TaskRecord {
    key: parse_task_key(&row.key, "tasks.task_key")?,
    linked_issues: read_issues(connection, "task_issues", repo, &row.key)?,
    parent_issue,
    pr_number,
    blocked_by_issues: read_issues(connection, "task_blockers", repo, &row.key)?,
    state: parse_task_state(&row.state)?,
    priority: parse_priority(row.priority, "tasks.priority_tier")?,
    override_priority: row.override_priority.map(|p| parse_priority(p, "tasks.override_priority")).transpose()?,
    excluded_locally,
    excluded_by_label,
    pr_updated_at,
    pr_merged_at,
    unclosed_issue_notified,
    lease: read_lease(connection, repo, &row.key, slots)?,
    attempts,
    next_retry_at,
    last_webhook_observed_at,
    last_github_updated_at,
    last_observed_github_state: row.observed.as_deref().map(parse_observed).transpose()?,
  })
}

fn numbers(row: &TaskRow) -> Result<(Option<IssueNumber>, Option<PrNumber>, AttemptCount), StoreError> {
  let parent = row
    .parent_issue
    .map(|n| {
      u64::try_from(n).ok().and_then(|n| IssueNumber::new(n).ok()).ok_or_else(|| corrupt("tasks.parent_issue", n))
    })
    .transpose()?;
  let pr = row
    .pr_number
    .map(|n| u64::try_from(n).ok().and_then(|n| PrNumber::new(n).ok()).ok_or_else(|| corrupt("tasks.pr_number", n)))
    .transpose()?;
  let attempts = u8::try_from(row.attempts).map_err(|_| corrupt("tasks.attempts", row.attempts))?;
  Ok((parent, pr, AttemptCount::new(attempts)))
}

fn read_lease(
  connection: &Connection,
  repo: &str,
  task: &str,
  slots: &[SlotRecord],
) -> Result<Option<LeaseRecord>, StoreError> {
  let row: Option<(String, i64, i64, Option<i64>)> = connection
    .prepare_cached(
      "SELECT worker_id, epoch, effective_activity_at, grace_deadline FROM leases WHERE repo_id = ?1 AND task_key = ?2",
    )?
    .query_row([repo, task], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
    .optional()?;
  let Some((worker, epoch, activity, grace)) = row else {
    return Ok(None);
  };
  let worker_key = slots
    .iter()
    .find(|slot| slot.worker_id.as_str() == worker)
    .map(|slot| slot.worker_key)
    .ok_or_else(|| corrupt("leases.worker_id", &worker))?;
  let epoch = FencingEpoch::new(from_sql_int(epoch, "leases.epoch")?).map_err(|_| corrupt("leases.epoch", epoch))?;
  Ok(Some(LeaseRecord {
    worker_key,
    epoch,
    effective_activity_at: worksteal_domain::TimestampSecs::new(from_sql_int(
      activity,
      "leases.effective_activity_at",
    )?),
    grace_deadline: opt_time_from_sql(grace, "leases.grace_deadline")?,
  }))
}
