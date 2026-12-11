//! Outbox 行の種類・冪等キー・ペイロード JSON。

use serde::Serialize;
use worksteal_domain::{DomainEffect, FencingEpoch, TaskKey, WorkerKey};

use super::StoreError;
use super::audit_row::reason_code;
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

#[cfg(test)]
mod tests {
  use worksteal_domain::{DomainEffect, EscalationReason, FencingEpoch, RestrictedAction, TaskKey};

  use super::outbox_row;
  use crate::{IdempotencyKey, KeyInternTable, RepoId, WorkerId};

  /// GitHub の上限いっぱいの名前（owner 39・repo 100）。
  fn longest_repo() -> RepoId {
    RepoId::parse(&format!("{}/{}", "o".repeat(39), "r".repeat(100))).expect("repo")
  }

  #[test]
  fn every_outbox_key_shape_parses_as_an_idempotency_key() {
    let repo = longest_repo();
    let mut interns = KeyInternTable::new();
    let worker_key = interns.intern_worker(&WorkerId::parse("worker-1").expect("worker")).expect("intern");
    let task_key = TaskKey::new(u64::MAX, u64::MAX);
    let epoch = FencingEpoch::new(u64::MAX).expect("epoch");
    let actions = [
      RestrictedAction::ForcePush,
      RestrictedAction::BranchProtectionChange,
      RestrictedAction::DesignApproval,
      RestrictedAction::CiWorkflowChangeApproval,
      RestrictedAction::ExternalRepoOperation,
    ];
    let mut effects: Vec<DomainEffect> = actions
      .into_iter()
      .map(|action| DomainEffect::NotifyLieutenant {
        task_key,
        pr_number: None,
        reason: EscalationReason::RestrictedAction(action),
        unclosed_issues: Vec::new(),
      })
      .collect();
    effects.push(DomainEffect::SpawnWorker { worker_key, task_key, epoch });
    effects.push(DomainEffect::InterruptWorker { worker_key, task_key, stale_epoch: epoch });
    let mut longest = 0;
    for effect in &effects {
      let row = outbox_row(effect, &repo, &interns, u64::MAX, usize::MAX).expect("row");
      let key = IdempotencyKey::parse(&row.idempotency_key).expect("outbox key must parse");
      assert_eq!(key.as_str(), row.idempotency_key);
      longest = longest.max(row.idempotency_key.len());
    }
    assert_eq!(longest, 258);
  }
}
