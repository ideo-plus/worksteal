//! 前 Run の照合で確認した、dispatch 不明の停止 1 件の旧担当（B2・Issue #73）。

use rusqlite::Connection;
use serde_json::json;
use worksteal_domain::TimestampSecs;

use super::{AuditRecord, CommitBatch, StoreError};
use crate::{DispatchId, IdempotencyKey, InterruptOrder, OutboxPayload, OutboxStatus, OutboxTransition, RepoId};

/// 旧 Run の停止を照合する呼び出し：旧 Run・`(起動キー, 停止キー)`・停止命令から、停止の対象を特定する。
pub type StopReconciler<'a> =
  dyn FnMut(&str, (&IdempotencyKey, &IdempotencyKey), &InterruptOrder) -> Result<StopReconciliation, StoreError> + 'a;

/// 旧 Run の一覧で、停止の対象を特定した結果。特定できなければこの値を作らず、Run の受け入れを保留する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReconciliation {
  /// 印で旧担当を特定し、そのプロセスの終了を確認した。停止の義務は果たされた。
  Exited(DispatchId),
  /// 印で旧担当を特定したが、終了は確認していない。停止の義務は残り、その dispatch へ停止を送る（Run に依らない）。
  Identified(DispatchId),
  /// 一覧の全件性を保証できるポートが、旧担当の不在を確定した（Orca CLI は返さない）。
  Absent,
}

/// 旧 Run の dispatch 不明の未処理の停止ごとに、元の Run で停止の対象を特定する。特定できなければ失敗を返し、
/// 呼び出し側のトランザクションを巻き戻す。
pub(super) fn reconcile_open_stops(
  tx: &Connection,
  (previous, current): (Option<&str>, &str),
  batch: &mut CommitBatch,
  reconcile_stop: &mut StopReconciler<'_>,
) -> Result<(), StoreError> {
  // Run 切替前にすでに dispatch が既知だった未完了停止（STOP_UNKNOWN 監視中を含む）にも旧 Run を記録し、
  // identified_stops 計上と previous_run_stops_open による全リポジトリ起動保留から漏らさない。
  if let Some(run) = previous {
    tx.execute(
      "UPDATE outbox_entries
       SET payload_json = json_set(payload_json, '$.lookup_run', ?1)
       WHERE effect_type = 'InterruptWorker'
         AND status NOT IN ('delivered', 'dead_letter')
         AND json_extract(payload_json, '$.dispatch_id') IS NOT NULL
         AND json_extract(payload_json, '$.lookup_run') IS NULL",
      [run],
    )?;
  }
  for (key, repo, order, attempts) in open_unidentified_stops(tx)? {
    let Some(run) = order.lookup_run.as_deref().or(previous) else {
      return Err(StoreError::RecoveryHeld("cannot resolve interrupt without the original Orca run".into()));
    };
    let spawn = crate::outbox::spawn_key(&order.repo, &order.task, order.stale_epoch)
      .map_err(|_| StoreError::RecoveryHeld("the stop has no valid launch key".into()))?;
    let resolution = reconcile_stop(run, (&spawn, &key), &order)?;
    if matches!(resolution, StopReconciliation::Identified(_)) {
      tx.execute(
        "UPDATE outbox_entries SET payload_json=json_set(payload_json,'$.lookup_run',?2) WHERE idempotency_key=?1",
        rusqlite::params![key.as_str(), run],
      )?;
    }
    let (status, located, name, attempts) = stop_outcome(resolution, attempts);
    batch.audits.push(AuditRecord {
      event_type: "OrcaRunStopReconciled",
      repo: Some(repo),
      task: Some(order.task.clone()),
      epoch: Some(order.stale_epoch.get()),
      summary: json!({
        "resolution": name,
        "dispatch": located.as_ref().map(DispatchId::as_str),
        "orca_run_id": current,
        "previous_orca_run_id": run,
      }),
    });
    batch.transitions.push(OutboxTransition { located_dispatch: located, key, status, attempts, last_error: None });
  }
  Ok(())
}

fn open_unidentified_stops(tx: &Connection) -> Result<Vec<(IdempotencyKey, RepoId, InterruptOrder, u32)>, StoreError> {
  let mut statement = tx.prepare(
    "SELECT idempotency_key, repo_id, payload_json, attempt FROM outbox_entries
       WHERE effect_type='InterruptWorker' AND status IN ('pending','in_flight','failed_retry')
         AND json_extract(payload_json,'$.dispatch_id') IS NULL ORDER BY commit_seq, effect_index",
  )?;
  let rows = statement
    .query_map([], |row| {
      Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?))
    })?
    .collect::<Result<Vec<_>, _>>()?;
  rows
    .into_iter()
    .map(|(key, repo, payload, attempt)| {
      let key = IdempotencyKey::parse(&key)
        .map_err(|_| StoreError::Corrupt { column: "outbox_entries.idempotency_key", value: key })?;
      let repo =
        RepoId::parse(&repo).map_err(|_| StoreError::Corrupt { column: "outbox_entries.repo_id", value: repo })?;
      let OutboxPayload::Interrupt(order) = crate::outbox::decode_payload(&key, &repo, &payload)? else {
        return Err(StoreError::SchemaMismatch);
      };
      let attempts = u32::try_from(attempt)
        .map_err(|_| StoreError::Corrupt { column: "outbox_entries.attempt", value: attempt.to_string() })?;
      Ok((key, repo, order, attempts))
    })
    .collect()
}

fn stop_outcome(
  resolution: StopReconciliation,
  attempts: u32,
) -> (OutboxStatus, Option<DispatchId>, &'static str, u32) {
  match resolution {
    | StopReconciliation::Exited(dispatch) => (OutboxStatus::Delivered, Some(dispatch), "exited", attempts),
    | StopReconciliation::Absent => (OutboxStatus::Delivered, None, "absent", attempts),
    | StopReconciliation::Identified(dispatch) => {
      (OutboxStatus::FailedRetry { attempt: 0, next_at: TimestampSecs::new(0) }, Some(dispatch), "identified", 0)
    },
  }
}
