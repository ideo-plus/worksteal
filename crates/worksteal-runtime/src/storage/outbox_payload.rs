//! Outbox 行の種類・冪等キー・ペイロード JSON。

use serde::Serialize;
use worksteal_domain::{DomainEffect, EscalationReason, FencingEpoch, TaskKey, WorkerKey};

use super::StoreError;
use super::column_codec::task_key_text;
use crate::{KeyInternTable, RepoId};

/// 外部アダプタへ渡す効果の内容（`worker_key` は外部識別子へ解決済み）。
#[derive(Serialize)]
#[serde(tag = "type")]
enum OutboxPayload<'a> {
  SpawnWorker { worker_id: &'a str, task_ulid: String, epoch: u64 },
  ResumeWorker { worker_id: &'a str, task_ulid: String, epoch: u64 },
  InterruptWorker { worker_id: &'a str, task_ulid: String, stale_epoch: u64 },
  NotifyLieutenant { task_ulid: String, pr_number: Option<u64>, reason: String, unclosed_issues: Vec<u64> },
}

/// `outbox_entries` 1 行分の値。
pub(crate) struct OutboxRow {
  pub(crate) effect_type: &'static str,
  pub(crate) idempotency_key: String,
  pub(crate) task_key: String,
  pub(crate) epoch: Option<FencingEpoch>,
  pub(crate) payload_json: String,
}

/// 効果を Outbox の行にする。冪等キーは再送でも同じ値になるよう、配送先と世代（通知はコミット番号）で決める。
pub(crate) fn outbox_row(
  effect: &DomainEffect,
  repo: &RepoId,
  interns: &KeyInternTable,
  commit_seq: u64,
  index: usize,
) -> Result<OutboxRow, StoreError> {
  let worker = |key: WorkerKey| {
    interns
      .worker_id(key)
      .map(|id| id.as_str())
      .ok_or_else(|| StoreError::UnknownKey { key: format!("worker {}", key.get()) })
  };
  let (effect_type, task, epoch, prefix, payload) = match effect {
    | DomainEffect::SpawnWorker { worker_key, task_key, epoch } => {
      let payload = OutboxPayload::SpawnWorker {
        worker_id: worker(*worker_key)?,
        task_ulid: task_key_text(*task_key),
        epoch: epoch.get(),
      };
      ("SpawnWorker", *task_key, Some(*epoch), "spawn", payload)
    },
    | DomainEffect::ResumeWorker { worker_key, task_key, epoch } => {
      let payload = OutboxPayload::ResumeWorker {
        worker_id: worker(*worker_key)?,
        task_ulid: task_key_text(*task_key),
        epoch: epoch.get(),
      };
      ("ResumeWorker", *task_key, Some(*epoch), "spawn", payload)
    },
    | DomainEffect::InterruptWorker { worker_key, task_key, stale_epoch } => {
      let payload = OutboxPayload::InterruptWorker {
        worker_id: worker(*worker_key)?,
        task_ulid: task_key_text(*task_key),
        stale_epoch: stale_epoch.get(),
      };
      ("InterruptWorker", *task_key, Some(*stale_epoch), "interrupt", payload)
    },
    | DomainEffect::NotifyLieutenant { task_key, pr_number, reason, unclosed_issues } => {
      let payload = OutboxPayload::NotifyLieutenant {
        task_ulid: task_key_text(*task_key),
        pr_number: pr_number.map(|pr| pr.get()),
        reason: reason_code(*reason),
        unclosed_issues: unclosed_issues.iter().map(|issue| issue.get()).collect(),
      };
      ("NotifyLieutenant", *task_key, None, "notify", payload)
    },
  };
  let idempotency_key = idempotency_key(prefix, repo, task, epoch, effect, commit_seq, index);
  let payload_json = serde_json::to_string(&payload).map_err(StoreError::Payload)?;
  Ok(OutboxRow { effect_type, idempotency_key, task_key: task_key_text(task), epoch, payload_json })
}

fn idempotency_key(
  prefix: &str,
  repo: &RepoId,
  task: TaskKey,
  epoch: Option<FencingEpoch>,
  effect: &DomainEffect,
  commit_seq: u64,
  index: usize,
) -> String {
  let ulid = task_key_text(task);
  match (epoch, effect) {
    | (_, DomainEffect::NotifyLieutenant { reason, .. }) => {
      format!("{prefix}:{repo}:{ulid}:{}:{commit_seq}:{index}", reason_code(*reason))
    },
    | (Some(epoch), _) => format!("{prefix}:{repo}:{ulid}:{}", epoch.get()),
    | (None, _) => format!("{prefix}:{repo}:{ulid}:{commit_seq}:{index}"),
  }
}

fn reason_code(reason: EscalationReason) -> String {
  match reason {
    | EscalationReason::PoisonPill { .. } => "PoisonPill".to_string(),
    | EscalationReason::RestrictedAction(action) => format!("RestrictedAction:{action:?}"),
    | EscalationReason::UnpushedDiffUnsafe => "UnpushedDiffUnsafe".to_string(),
    | EscalationReason::UnclosedIssuesAfterMerge => "UnclosedIssuesAfterMerge".to_string(),
  }
}
