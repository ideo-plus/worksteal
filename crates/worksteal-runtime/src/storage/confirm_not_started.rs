//! 運用者が外部確認のうえ 1 件ずつ未起動を確定する操作（Issue #73 案 1a）。

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;
use worksteal_domain::TimestampSecs;

use super::{AuditRecord, CommitBatch, ConfirmNotStartedKind, StoreError, batch_writer};
use crate::{IdempotencyKey, OutboxPayload, OutboxStatus, OutboxTransition, RepoId, TaskUlid};

/// 運用者の明示確認で未起動と確定した行の `outbox_entries.last_error_code` に残す固定符号。
pub const OPERATOR_CONFIRMED_NOT_STARTED: &str = "operator_confirmed_not_started";

/// `SqliteStore::confirm_not_started` の結果（冪等）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmNotStartedOutcome {
  /// 対象の冪等キー。
  pub key: IdempotencyKey,
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// 対象タスク（分かる場合）。
  pub task: Option<TaskUlid>,
  /// 対象行の種別。
  pub kind: ConfirmNotStartedKind,
  /// 既に明示確認済みだったか（冪等再実行なら `true`）。
  pub already_confirmed: bool,
  /// `--dry-run` による副作用 0 の事前評価か。
  pub dry_run: bool,
}

struct StoredRow {
  repo: RepoId,
  task: Option<TaskUlid>,
  epoch: Option<u64>,
  effect_type: String,
  status: String,
  attempt: u32,
  last_error: Option<String>,
  payload: OutboxPayload,
}

/// 読み取り専用で `confirm-not-started` の対象を評価する（副作用 0）。
pub(super) fn preview_confirm(tx: &Connection, key: &IdempotencyKey) -> Result<ConfirmNotStartedOutcome, StoreError> {
  let (outcome, _) = evaluate_confirm(tx, key, true)?;
  Ok(outcome)
}

fn evaluate_confirm(
  tx: &Connection,
  key: &IdempotencyKey,
  dry_run: bool,
) -> Result<(ConfirmNotStartedOutcome, Option<StoredRow>), StoreError> {
  let Some(row) = load_row(tx, key)? else {
    return Err(StoreError::RecoveryHeld(format!("confirm-not-started: outbox entry `{key}` not found")));
  };
  let (kind, already_confirmed) = classify_row(tx, key, &row)?;
  let outcome = ConfirmNotStartedOutcome {
    key: key.clone(),
    repo: row.repo.clone(),
    task: row.task.clone(),
    kind,
    already_confirmed,
    dry_run,
  };
  Ok((outcome, (!already_confirmed).then_some(row)))
}

/// 書き込みトランザクション内で `confirm-not-started` を適用し、監査行を記録する（冪等）。
pub(super) fn apply_confirm(
  tx: &Transaction<'_>,
  key: &IdempotencyKey,
  at: TimestampSecs,
) -> Result<ConfirmNotStartedOutcome, StoreError> {
  let (outcome, pending_row) = evaluate_confirm(tx, key, false)?;
  let Some(row) = pending_row else {
    return Ok(outcome);
  };
  let target_status = match outcome.kind {
    | ConfirmNotStartedKind::Launch => OutboxStatus::DeadLetter,
    | ConfirmNotStartedKind::Interrupt => OutboxStatus::Delivered,
  };
  let mut batch = CommitBatch::default();
  batch.transitions.push(OutboxTransition {
    key: key.clone(),
    status: target_status,
    attempts: row.attempt,
    last_error: Some(OPERATOR_CONFIRMED_NOT_STARTED.to_string()),
    located_dispatch: None,
  });
  batch.audits.push(AuditRecord {
    event_type: "OperatorConfirmedNotStarted",
    repo: Some(row.repo),
    task: row.task,
    epoch: row.epoch,
    summary: json!({
      "idempotency_key": key.as_str(),
      "effect_type": row.effect_type,
      "kind": outcome.kind.as_str(),
      "previous_status": row.status,
    }),
  });
  batch_writer::write_side_batch(tx, &batch, at)?;
  Ok(outcome)
}

fn load_row(tx: &Connection, key: &IdempotencyKey) -> Result<Option<StoredRow>, StoreError> {
  type RowCols = (String, Option<String>, Option<i64>, String, String, i64, Option<String>, String);
  let raw: Option<RowCols> = tx
    .query_row(
      "SELECT repo_id, task_key, epoch, effect_type, status, attempt, last_error_code, payload_json
         FROM outbox_entries WHERE idempotency_key = ?1",
      params![key.as_str()],
      |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?))
      },
    )
    .optional()?;
  let Some((repo, task, epoch, effect_type, status, attempt, last_error, payload_json)) = raw else {
    return Ok(None);
  };
  let repo = RepoId::parse(&repo).map_err(|_| StoreError::Corrupt { column: "outbox_entries.repo_id", value: repo })?;
  let task = task
    .map(|t| TaskUlid::parse(&t).map_err(|_| StoreError::Corrupt { column: "outbox_entries.task_key", value: t }))
    .transpose()?;
  let epoch = epoch
    .map(|e| u64::try_from(e).map_err(|_| StoreError::Corrupt { column: "outbox_entries.epoch", value: e.to_string() }))
    .transpose()?;
  let attempt = u32::try_from(attempt)
    .map_err(|_| StoreError::Corrupt { column: "outbox_entries.attempt", value: attempt.to_string() })?;
  let payload = crate::outbox::decode_payload(key, &repo, &payload_json)?;
  Ok(Some(StoredRow { repo, task, epoch, effect_type, status, attempt, last_error, payload }))
}

fn classify_row(
  tx: &Connection,
  key: &IdempotencyKey,
  row: &StoredRow,
) -> Result<(ConfirmNotStartedKind, bool), StoreError> {
  match &row.payload {
    | OutboxPayload::Launch(order) => {
      if row.last_error.as_deref() == Some(OPERATOR_CONFIRMED_NOT_STARTED) && row.status == "dead_letter" {
        return Ok((ConfirmNotStartedKind::Launch, true));
      }
      if has_recorded_dispatch(tx, &row.repo, &order.launch.task, order.launch.epoch.get())? {
        return Err(StoreError::RecoveryHeld(format!(
          "confirm-not-started rejected: `{key}` already has a recorded dispatch"
        )));
      }
      if !matches!(row.status.as_str(), "in_flight" | "failed_retry") {
        return Err(StoreError::RecoveryHeld(format!(
          "confirm-not-started rejected: launch `{key}` is in status `{}` (expected in_flight or failed_retry)",
          row.status
        )));
      }
      Ok((ConfirmNotStartedKind::Launch, false))
    },
    | OutboxPayload::Interrupt(order) => {
      if row.last_error.as_deref() == Some(OPERATOR_CONFIRMED_NOT_STARTED) && row.status == "delivered" {
        return Ok((ConfirmNotStartedKind::Interrupt, true));
      }
      if order.dispatch.is_some() {
        return Err(StoreError::RecoveryHeld(format!(
          "confirm-not-started rejected: stop `{key}` already has a known dispatch"
        )));
      }
      if !matches!(row.status.as_str(), "pending" | "in_flight" | "failed_retry") {
        return Err(StoreError::RecoveryHeld(format!(
          "confirm-not-started rejected: stop `{key}` is in status `{}`",
          row.status
        )));
      }
      Ok((ConfirmNotStartedKind::Interrupt, false))
    },
    | OutboxPayload::Notice(_) => {
      Err(StoreError::RecoveryHeld(format!("confirm-not-started rejected: `{key}` is a notice, not a launch or stop")))
    },
  }
}

fn has_recorded_dispatch(tx: &Connection, repo: &RepoId, task: &TaskUlid, epoch: u64) -> Result<bool, StoreError> {
  let epoch_sql = i64::try_from(epoch).unwrap_or(i64::MAX);
  let count: i64 = tx.query_row(
    "SELECT count(*) FROM worker_dispatches
       WHERE repo_id = ?1 AND task_key = ?2 AND epoch = ?3 AND dispatch_id IS NOT NULL",
    params![repo.as_str(), task.as_str(), epoch_sql],
    |row| row.get(0),
  )?;
  Ok(count > 0)
}
