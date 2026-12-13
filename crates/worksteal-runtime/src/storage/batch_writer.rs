//! `CommitBatch` を開いているトランザクションの中で行へ書く。

use rusqlite::{Transaction, params};

use super::column_codec::{from_sql_int, to_sql_int};
use super::{AuditRecord, CommitBatch, DispatchRecord, StoreError};
use crate::outbox::encode_payload;
use crate::{IdempotencyKey, OutboxRecord, OutboxTransition, WorktreePath};

/// ドメインのステップを進めず、現 commit_seq の空き位置から書く。
pub(super) fn write_side_batch(
  tx: &Transaction<'_>,
  batch: &CommitBatch,
  at: worksteal_domain::TimestampSecs,
) -> Result<Vec<IdempotencyKey>, StoreError> {
  let (commit_seq, first_index) = side_position(tx)?;
  write_batch(tx, batch, commit_seq, first_index, to_sql_int(at.get(), "created_at")?)
}

/// 行の束を書き、既存のキーと重なって挿入しなかった Outbox 行のキーを返す。
///
/// 新しい Outbox 行は `(commit_seq, first_index + i)` の位置に置く。
pub(crate) fn write_batch(
  tx: &Transaction<'_>,
  batch: &CommitBatch,
  commit_seq: u64,
  first_index: u64,
  at: i64,
) -> Result<Vec<IdempotencyKey>, StoreError> {
  let mut skipped = Vec::new();
  let mut index = first_index;
  for row in &batch.outbox {
    if insert_outbox(tx, row, commit_seq, index, at)? {
      index += 1;
    } else {
      skipped.push(row.key.clone());
    }
  }
  for transition in &batch.transitions {
    write_transition(tx, transition)?;
  }
  for audit in &batch.audits {
    write_audit(tx, audit, commit_seq, at)?;
  }
  for dispatch in &batch.dispatches {
    write_dispatch(tx, dispatch)?;
  }
  write_webhook_batch(tx, batch)?;
  if let Some(hash) = batch.config_hash {
    tx.execute("UPDATE scheduler_meta SET config_hash = ?1 WHERE id = 1", [hash.to_hex()])?;
  }
  Ok(skipped)
}

fn write_webhook_batch(tx: &Transaction<'_>, batch: &CommitBatch) -> Result<(), StoreError> {
  if let Some((delivery, received_at)) = &batch.webhook {
    insert_webhook_dedup(tx, delivery, *received_at)?;
  }
  for (delivery, received_at) in &batch.extra_webhooks {
    insert_webhook_dedup(tx, delivery, *received_at)?;
  }
  for fact in &batch.issue_observations {
    fact.write(tx)?;
  }
  for order in &batch.refetch {
    order.write(tx)?;
  }
  if let Some(done) = &batch.refetch_done {
    tx.execute("DELETE FROM webhook_refetch WHERE delivery_id=?1", [done.encode()])?;
  }
  Ok(())
}

fn insert_webhook_dedup(
  tx: &Transaction<'_>,
  delivery: &super::WebhookKey,
  received_at: worksteal_domain::TimestampSecs,
) -> Result<(), StoreError> {
  let id = delivery.encode();
  tx.prepare_cached(
    "INSERT INTO webhook_dedup (delivery_id, received_at, payload_hash) VALUES (?1, ?2, ?1) ON CONFLICT DO NOTHING",
  )?
  .execute(params![id, to_sql_int(received_at.get(), "webhook_dedup.received_at")?])?;
  Ok(())
}

/// Shell だけの小さなトランザクションの位置：現在の `commit_seq` と、その中で次に空いている `effect_index`。
pub(crate) fn side_position(tx: &Transaction<'_>) -> Result<(u64, u64), StoreError> {
  let seq: i64 = tx.query_row("SELECT commit_seq FROM scheduler_meta WHERE id = 1", [], |row| row.get(0))?;
  let next: Option<i64> =
    tx.query_row("SELECT MAX(effect_index) + 1 FROM outbox_entries WHERE commit_seq = ?1", [seq], |row| row.get(0))?;
  let first = next.map(|n| from_sql_int(n, "outbox_entries.effect_index")).transpose()?.unwrap_or(0);
  Ok((from_sql_int(seq, "scheduler_meta.commit_seq")?, first))
}

fn insert_outbox(
  tx: &Transaction<'_>,
  row: &OutboxRecord,
  commit_seq: u64,
  index: u64,
  at: i64,
) -> Result<bool, StoreError> {
  let inserted = tx
    .prepare_cached(
      "INSERT INTO outbox_entries (idempotency_key, commit_seq, effect_index, repo_id, task_key, epoch, effect_type,
         payload_json, status, attempt, next_at, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, ?11)
         ON CONFLICT(idempotency_key) DO NOTHING",
    )?
    .execute(params![
      row.key.as_str(),
      to_sql_int(commit_seq, "outbox_entries.commit_seq")?,
      to_sql_int(index, "outbox_entries.effect_index")?,
      row.repo.as_str(),
      row.task.as_ref().map(|t| t.as_str().to_string()),
      row.epoch.map(|e| to_sql_int(e.get(), "outbox_entries.epoch")).transpose()?,
      row.payload.effect_type(),
      encode_payload(&row.payload)?,
      row.status.column(),
      row.attempts,
      at,
    ])?;
  Ok(inserted == 1)
}

fn write_transition(tx: &Transaction<'_>, transition: &OutboxTransition) -> Result<(), StoreError> {
  let next_at = match transition.status {
    | crate::OutboxStatus::FailedRetry { next_at, .. } => Some(to_sql_int(next_at.get(), "outbox_entries.next_at")?),
    | _ => None,
  };
  tx.prepare_cached(
    "UPDATE outbox_entries SET status = ?2, attempt = ?3, next_at = ?4, last_error_code = COALESCE(?5, last_error_code),
       payload_json = CASE WHEN ?6 IS NULL THEN payload_json ELSE json_set(payload_json,'$.dispatch_id',?6) END
       WHERE idempotency_key = ?1",
  )?
  .execute(params![
    transition.key.as_str(),
    transition.status.column(),
    transition.attempts,
    next_at,
    transition.last_error, transition.located_dispatch.as_ref().map(crate::DispatchId::as_str)
  ])?;
  Ok(())
}

fn write_audit(tx: &Transaction<'_>, audit: &AuditRecord, commit_seq: u64, at: i64) -> Result<(), StoreError> {
  tx.prepare_cached(
    "INSERT INTO audit_events (commit_seq, occurred_at, repo_id, task_key, epoch, event_type, summary)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
  )?
  .execute(params![
    to_sql_int(commit_seq, "audit_events.commit_seq")?,
    at,
    audit.repo.as_ref().map(|r| r.as_str().to_string()),
    audit.task.as_ref().map(|t| t.as_str().to_string()),
    audit.epoch.map(|e| to_sql_int(e, "audit_events.epoch")).transpose()?,
    audit.event_type,
    audit.summary.to_string(),
  ])?;
  Ok(())
}

fn write_dispatch(tx: &Transaction<'_>, dispatch: &DispatchRecord) -> Result<(), StoreError> {
  tx.prepare_cached(
    "INSERT INTO worker_dispatches (repo_id, worker_id, epoch, task_key, dispatch_id, worktree_path, started_at)
       VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
       ON CONFLICT(repo_id, worker_id, epoch) DO UPDATE SET
         dispatch_id = COALESCE(excluded.dispatch_id, dispatch_id),
         worktree_path = COALESCE(excluded.worktree_path, worktree_path)",
  )?
  .execute(params![
    dispatch.repo.as_str(),
    dispatch.worker.as_str(),
    to_sql_int(dispatch.epoch.get(), "worker_dispatches.epoch")?,
    dispatch.task.as_str(),
    dispatch.dispatch.as_ref().map(|d| d.as_str().to_string()),
    dispatch.worktree.as_ref().map(WorktreePath::to_stored),
    to_sql_int(dispatch.started_at.get(), "worker_dispatches.started_at")?,
  ])?;
  Ok(())
}
