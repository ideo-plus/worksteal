//! `PreparedStep` を 1 トランザクションの中で行へ書く。
//!
//! 順序に意味がある。(1) `scheduler_meta` を先に更新する（新しいリースの世代が旧 `next_epoch` と等しくても
//! `leases_epoch_below_next` が通るように）。(2) 触ったプールの行を子から親へ消し、親から子へ入れ直す
//! （`seq`・`task_order` などの UNIQUE は文ごとに検査されるので、行単位の更新だと詰め直しで一時衝突する）。

use rusqlite::{Transaction, params};
use worksteal_domain::{DomainEvent, RepoPool, Task};

use super::StoreError;
use super::column_codec::{
  observed_text, opt_time_to_sql, slot_state_text, task_key_text, task_state_text, to_sql_int,
};
use super::outbox_payload::outbox_row;
use crate::{KeyInternTable, PreparedStep, RepoId};

pub(crate) fn write_step(tx: &Transaction<'_>, step: &PreparedStep) -> Result<(), StoreError> {
  let commit_seq = advance_meta(tx, step)?;
  for (_, repo) in step.removed() {
    delete_pool_rows(tx, repo.as_str())?;
    tx.execute("DELETE FROM repo_state WHERE repo_id = ?1", [repo.as_str()])?;
  }
  for pool in step.pools() {
    write_pool(tx, pool, step.interns())?;
  }
  let Some(repo_key) = step.outcome_repo() else {
    return Ok(());
  };
  let repo = repo_id(step.interns(), repo_key)?;
  let at = to_sql_int(step.prepared_at().get(), "created_at")?;
  for (index, effect) in step.effects().iter().enumerate() {
    let row = outbox_row(effect, repo, step.interns(), commit_seq, index)?;
    tx.prepare_cached(
      "INSERT INTO outbox_entries (idempotency_key, commit_seq, effect_index, repo_id, task_key, epoch, effect_type,
         payload_json, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'pending', ?9)",
    )?
    .execute(params![
      row.idempotency_key,
      to_sql_int(commit_seq, "outbox_entries.commit_seq")?,
      to_sql_int(index as u64, "outbox_entries.effect_index")?,
      repo.as_str(),
      row.task_key,
      row.epoch.map(|e| to_sql_int(e.get(), "outbox_entries.epoch")).transpose()?,
      row.effect_type,
      row.payload_json,
      at,
    ])?;
  }
  for event in step.events() {
    write_audit(tx, event, repo, commit_seq, at)?;
  }
  Ok(())
}

/// `commit_seq` が基点と一致するときだけ進め、新しい `commit_seq` を返す。
fn advance_meta(tx: &Transaction<'_>, step: &PreparedStep) -> Result<u64, StoreError> {
  let base = to_sql_int(step.base_seq(), "scheduler_meta.commit_seq")?;
  let changed = tx.execute(
    "UPDATE scheduler_meta SET next_epoch = ?1, global_paused = ?2, commit_seq = commit_seq + 1
      WHERE id = 1 AND commit_seq = ?3",
    params![to_sql_int(step.next_epoch().get(), "scheduler_meta.next_epoch")?, step.global_paused(), base],
  )?;
  if changed == 0 {
    return Err(StoreError::StaleStep { expected: step.base_seq() });
  }
  Ok(step.base_seq() + 1)
}

fn repo_id(interns: &KeyInternTable, key: worksteal_domain::RepoKey) -> Result<&RepoId, StoreError> {
  interns.repo_id(key).ok_or_else(|| StoreError::UnknownKey { key: format!("repo {}", key.get()) })
}

fn delete_pool_rows(tx: &Transaction<'_>, repo: &str) -> Result<(), StoreError> {
  for table in
    ["leases", "local_deques", "global_queue_entries", "task_blockers", "task_issues", "tasks", "worker_slots"]
  {
    tx.prepare_cached(&format!("DELETE FROM {table} WHERE repo_id = ?1"))?.execute([repo])?;
  }
  Ok(())
}

fn write_pool(tx: &Transaction<'_>, pool: &RepoPool, interns: &KeyInternTable) -> Result<(), StoreError> {
  let repo = repo_id(interns, pool.repo_key)?.as_str();
  let worktrees = preserved_worktrees(tx, repo)?;
  delete_pool_rows(tx, repo)?;
  tx.prepare_cached(
    "INSERT INTO repo_state (repo_id, repo_key, max_workers, paused) VALUES (?1, ?2, ?3, ?4)
       ON CONFLICT(repo_id) DO UPDATE SET repo_key = excluded.repo_key, max_workers = excluded.max_workers,
       paused = excluded.paused",
  )?
  .execute(params![repo, pool.repo_key.get(), pool.max_workers.get(), pool.paused])?;
  write_slots(tx, repo, pool, interns)?;
  for (order, task) in pool.tasks.iter().enumerate() {
    write_task(tx, repo, order, task)?;
  }
  for (seq, key) in pool.global_queue.entries.iter().enumerate() {
    tx.prepare_cached("INSERT INTO global_queue_entries (repo_id, seq, task_key) VALUES (?1, ?2, ?3)")?
      .execute(params![repo, to_sql_int(seq as u64, "global_queue_entries.seq")?, task_key_text(*key)])?;
  }
  write_leases(tx, repo, pool, interns, &worktrees)
}

fn write_slots(tx: &Transaction<'_>, repo: &str, pool: &RepoPool, interns: &KeyInternTable) -> Result<(), StoreError> {
  for (order, slot) in pool.slots.iter().enumerate() {
    let worker = worker_id(interns, slot.worker_key)?;
    tx.prepare_cached(
      "INSERT INTO worker_slots (repo_id, worker_id, worker_key, slot_order, state, current_task)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
      repo,
      worker,
      slot.worker_key.get(),
      to_sql_int(order as u64, "worker_slots.slot_order")?,
      slot_state_text(slot.state),
      slot.current_task.map(task_key_text),
    ])?;
    for (seq, key) in slot.local_deque.entries.iter().enumerate() {
      tx.prepare_cached("INSERT INTO local_deques (repo_id, worker_id, seq, task_key) VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![repo, worker, to_sql_int(seq as u64, "local_deques.seq")?, task_key_text(*key)])?;
    }
  }
  Ok(())
}

fn write_leases(
  tx: &Transaction<'_>,
  repo: &str,
  pool: &RepoPool,
  interns: &KeyInternTable,
  worktrees: &[(String, i64, String)],
) -> Result<(), StoreError> {
  for task in &pool.tasks {
    let Some(lease) = task.active_lease else { continue };
    let task_text = task_key_text(task.key);
    let epoch = to_sql_int(lease.epoch.get(), "leases.epoch")?;
    let worktree = worktrees.iter().find(|(key, e, _)| *key == task_text && *e == epoch).map(|(_, _, path)| path);
    tx.prepare_cached(
      "INSERT INTO leases (repo_id, task_key, worker_id, epoch, effective_activity_at, grace_deadline, worktree_path)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
      repo,
      task_text,
      worker_id(interns, lease.worker_key)?,
      epoch,
      to_sql_int(lease.effective_activity_at.get(), "leases.effective_activity_at")?,
      opt_time_to_sql(lease.grace_deadline, "leases.grace_deadline")?,
      worktree,
    ])?;
  }
  Ok(())
}

/// ドメイン外の列 `leases.worktree_path` を、同じタスク・同じ世代のリースに引き継ぐために退避する。
fn preserved_worktrees(tx: &Transaction<'_>, repo: &str) -> Result<Vec<(String, i64, String)>, StoreError> {
  let mut statement = tx.prepare_cached(
    "SELECT task_key, epoch, worktree_path FROM leases WHERE repo_id = ?1 AND worktree_path IS NOT NULL",
  )?;
  let rows = statement.query_map([repo], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
  Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

fn worker_id(interns: &KeyInternTable, key: worksteal_domain::WorkerKey) -> Result<&str, StoreError> {
  interns
    .worker_id(key)
    .map(|id| id.as_str())
    .ok_or_else(|| StoreError::UnknownKey { key: format!("worker {}", key.get()) })
}

fn write_task(tx: &Transaction<'_>, repo: &str, order: usize, task: &Task) -> Result<(), StoreError> {
  let key = task_key_text(task.key);
  tx.prepare_cached(
    "INSERT INTO tasks (repo_id, task_key, task_order, parent_issue, state, priority_tier, override_priority,
       excluded_locally, excluded_by_label, pr_number, pr_updated_at, pr_merged_at, unclosed_issue_notified, attempts,
       next_retry_at, last_webhook_observed_at, last_github_updated_at, last_observed_github_state)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
  )?
  .execute(params![
    repo,
    key,
    to_sql_int(order as u64, "tasks.task_order")?,
    task.parent_issue.map(|i| to_sql_int(i.get(), "tasks.parent_issue")).transpose()?,
    task_state_text(task.state),
    task.priority.rank(),
    task.override_priority.map(|p| p.rank()),
    task.excluded_locally,
    task.excluded_by_label,
    task.pr_number.map(|p| to_sql_int(p.get(), "tasks.pr_number")).transpose()?,
    opt_time_to_sql(task.pr_updated_at, "tasks.pr_updated_at")?,
    opt_time_to_sql(task.pr_merged_at, "tasks.pr_merged_at")?,
    task.unclosed_issue_notified,
    task.retry.attempts.get(),
    opt_time_to_sql(task.retry.next_retry_at, "tasks.next_retry_at")?,
    opt_time_to_sql(task.last_webhook_observed_at, "tasks.last_webhook_observed_at")?,
    opt_time_to_sql(task.last_github_updated_at, "tasks.last_github_updated_at")?,
    task.last_observed_github_state.map(observed_text),
  ])?;
  for issue in &task.linked_issues {
    tx.prepare_cached("INSERT INTO task_issues (repo_id, task_key, issue_number, is_active) VALUES (?1, ?2, ?3, ?4)")?
      .execute(params![repo, key, to_sql_int(issue.get(), "task_issues.issue_number")?, task.is_active()])?;
  }
  for issue in &task.blocked_by_issues {
    tx.prepare_cached("INSERT INTO task_blockers (repo_id, task_key, issue_number) VALUES (?1, ?2, ?3)")?
      .execute(params![repo, key, to_sql_int(issue.get(), "task_blockers.issue_number")?])?;
  }
  Ok(())
}

fn write_audit(
  tx: &Transaction<'_>,
  event: &DomainEvent,
  repo: &RepoId,
  commit_seq: u64,
  at: i64,
) -> Result<(), StoreError> {
  let summary = format!("{event:?}");
  let event_type = summary.split([' ', '{', '(']).next().unwrap_or_default().to_string();
  let (task, epoch) = event_subject(event);
  tx.prepare_cached(
    "INSERT INTO audit_events (commit_seq, occurred_at, repo_id, task_key, epoch, event_type, summary)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
  )?
  .execute(params![
    to_sql_int(commit_seq, "audit_events.commit_seq")?,
    at,
    repo.as_str(),
    task.map(task_key_text),
    epoch.map(|e| to_sql_int(e, "audit_events.epoch")).transpose()?,
    event_type,
    summary,
  ])?;
  Ok(())
}

fn event_subject(event: &DomainEvent) -> (Option<worksteal_domain::TaskKey>, Option<u64>) {
  match *event {
    | DomainEvent::TaskAssigned { task_key, epoch, .. } => (Some(task_key), Some(epoch.get())),
    | DomainEvent::TaskEnqueued { task_key, .. }
    | DomainEvent::TaskStateChanged { task_key, .. }
    | DomainEvent::PrLinked { task_key, .. }
    | DomainEvent::MergeQueueEjected { task_key, .. }
    | DomainEvent::LeaseExtended { task_key, .. }
    | DomainEvent::GraceDeadlineArmed { task_key, .. }
    | DomainEvent::WorkerFaulted { task_key, .. }
    | DomainEvent::TaskPriorityUpdated { task_key, .. }
    | DomainEvent::TaskExclusionChanged { task_key, .. }
    | DomainEvent::TaskEscalated { task_key, .. } => (Some(task_key), None),
    | DomainEvent::ObservationIgnored { task_key } => (task_key, None),
    | DomainEvent::PoolPauseChanged { .. } => (None, None),
  }
}
