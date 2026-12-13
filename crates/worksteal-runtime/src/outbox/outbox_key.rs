//! Outbox の冪等キーの組み立て。再送でも同じ値になるよう、配送先と世代（通知は確定番号と位置）で決める。

use worksteal_domain::{DomainEffect, FencingEpoch};

use crate::storage::reason_code;
use crate::{ConfigHash, IdError, IdempotencyKey, RepoId, TaskUlid};

/// ドメインの効果の行のキー。`spawn:`・`interrupt:` は世代、`notify:` は確定番号と効果の位置で一意にする。
pub(crate) fn effect_key(
  effect: &DomainEffect,
  repo: &RepoId,
  commit_seq: u64,
  index: usize,
) -> Result<IdempotencyKey, IdError> {
  let text = match effect {
    | DomainEffect::SpawnWorker { task_key, epoch, .. } | DomainEffect::ResumeWorker { task_key, epoch, .. } => {
      return spawn_key(repo, &TaskUlid::from_key(*task_key), *epoch);
    },
    | DomainEffect::InterruptWorker { task_key, stale_epoch, .. } => {
      return interrupt_key(repo, &TaskUlid::from_key(*task_key), *stale_epoch);
    },
    | DomainEffect::NotifyLieutenant { task_key, reason, .. } => {
      format!("notify:{repo}:{}:{}:{commit_seq}:{index}", TaskUlid::from_key(*task_key), reason_code(*reason))
    },
  };
  IdempotencyKey::parse(&text)
}

pub(crate) fn spawn_key(repo: &RepoId, task: &TaskUlid, epoch: FencingEpoch) -> Result<IdempotencyKey, IdError> {
  IdempotencyKey::parse(&format!("spawn:{repo}:{task}:{}", epoch.get()))
}

/// 旧担当の中断（ドメインの失効と Q13 の引き継ぎで同じ形。重なれば 1 行にまとまる）。
pub(crate) fn interrupt_key(
  repo: &RepoId,
  task: &TaskUlid,
  stale_epoch: FencingEpoch,
) -> Result<IdempotencyKey, IdError> {
  IdempotencyKey::parse(&format!("interrupt:{repo}:{task}:{}", stale_epoch.get()))
}

/// Q13 の引き継ぎ通知。
pub(crate) fn handover_key(repo: &RepoId, task: &TaskUlid, new_epoch: FencingEpoch) -> Result<IdempotencyKey, IdError> {
  IdempotencyKey::parse(&format!("handover:{repo}:{task}:{}", new_epoch.get()))
}

/// 設定の再読込失敗の通知。`attempt_seq` は DB の監査行から数え直すので再起動をまたいで重ならない。
pub(crate) fn reload_failed_key(active_hash: &ConfigHash, attempt_seq: u64) -> Result<IdempotencyKey, IdError> {
  IdempotencyKey::parse(&format!("reload-failed:{active_hash}:{attempt_seq}"))
}

/// 取り直しの失敗が続いたタスクの通知（タスクごとに 1 通。再起動で数え直しても重ならない）。
pub(crate) fn snapshot_unavailable_key(repo: &RepoId, task: &TaskUlid) -> Result<IdempotencyKey, IdError> {
  IdempotencyKey::parse(&format!("snapshot-unavailable:{repo}:{task}"))
}

/// 配送をあきらめた行を担当 Orca Bot へ知らせる通知。
pub(crate) fn dead_letter_key(abandoned: &IdempotencyKey) -> Result<IdempotencyKey, IdError> {
  IdempotencyKey::parse(&format!("dead-letter:{abandoned}"))
}

#[cfg(test)]
mod tests {
  use worksteal_domain::{DomainEffect, EscalationReason, FencingEpoch, RestrictedAction, TaskKey, WorkerKey};

  use super::{dead_letter_key, effect_key, handover_key, interrupt_key, reload_failed_key, snapshot_unavailable_key};
  use crate::{ConfigHash, IdempotencyKey, RepoId, TaskUlid};

  /// GitHub の上限いっぱいの名前（owner 39・repo 100）。
  fn longest_repo() -> RepoId {
    RepoId::parse(&format!("{}/{}", "o".repeat(39), "r".repeat(100))).expect("repo")
  }

  #[test]
  fn every_key_shape_fits_the_idempotency_key_bound_with_maximal_inputs() {
    let repo = longest_repo();
    let task_key = TaskKey::new(u64::MAX, u64::MAX);
    let task = TaskUlid::from_key(task_key);
    let epoch = FencingEpoch::new(u64::MAX).expect("epoch");
    let worker_key = WorkerKey::new(u32::MAX).expect("worker");
    let actions = [
      RestrictedAction::ForcePush,
      RestrictedAction::BranchProtectionChange,
      RestrictedAction::DesignApproval,
      RestrictedAction::CiWorkflowChangeApproval,
      RestrictedAction::ExternalRepoOperation,
    ];
    let mut keys: Vec<IdempotencyKey> = actions
      .into_iter()
      .map(|action| {
        let effect = DomainEffect::NotifyLieutenant {
          task_key,
          pr_number: None,
          reason: EscalationReason::RestrictedAction(action),
          unclosed_issues: Vec::new(),
        };
        effect_key(&effect, &repo, u64::MAX, usize::MAX).expect("notify key")
      })
      .collect();
    keys.push(effect_key(&DomainEffect::SpawnWorker { worker_key, task_key, epoch }, &repo, 0, 0).expect("spawn"));
    keys.push(interrupt_key(&repo, &task, epoch).expect("interrupt"));
    keys.push(handover_key(&repo, &task, epoch).expect("handover"));
    keys.push(reload_failed_key(&ConfigHash::of_entries(&[]), u64::MAX).expect("reload"));
    keys.push(snapshot_unavailable_key(&repo, &task).expect("snapshot unavailable"));
    let longest = keys.iter().map(|key| key.as_str().len()).max().unwrap_or(0);
    assert_eq!(longest, 258);
    let longest_dead =
      keys.iter().map(|key| dead_letter_key(key).expect("dead-letter key of every shape").as_str().len()).max();
    assert_eq!(longest_dead, Some(270));
  }

  #[test]
  fn spawn_and_resume_share_the_epoch_key_and_interrupts_collapse_across_sources() {
    let repo = RepoId::parse("acme/alpha").expect("repo");
    let task_key = TaskKey::new(0, 1);
    let worker_key = WorkerKey::new(1).expect("worker");
    let epoch = FencingEpoch::new(3).expect("epoch");
    let spawn = effect_key(&DomainEffect::SpawnWorker { worker_key, task_key, epoch }, &repo, 1, 0).expect("spawn");
    let resume = effect_key(&DomainEffect::ResumeWorker { worker_key, task_key, epoch }, &repo, 9, 4).expect("resume");
    assert_eq!(spawn, resume);
    let domain =
      effect_key(&DomainEffect::InterruptWorker { worker_key, task_key, stale_epoch: epoch }, &repo, 1, 0).expect("i");
    assert_eq!(domain, interrupt_key(&repo, &TaskUlid::from_key(task_key), epoch).expect("q13 interrupt"));
  }
}
