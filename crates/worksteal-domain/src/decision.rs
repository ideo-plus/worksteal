//! 作業ツリー引き継ぎ・権限境界・設定再読込枠縮小の純粋判定関数群。

use alloc::vec::Vec;

use crate::{
  AuthorityDecision, DomainError, MaxWorkers, RepoPool, RequestedAction, RestrictedAction, WorkerSlot, WorkerSlotState,
  WorktreeHandoverDecision, WorktreePolicy, WorktreeState,
};

/// 作業ツリー状態・ポリシー・安全条件 4 件の充足結果から引き継ぎ方針を決定する。
pub const fn decide_worktree_handover(
  wt_state: WorktreeState,
  policy: WorktreePolicy,
  existing_worktree_handover_safe: bool,
) -> WorktreeHandoverDecision {
  match wt_state {
    | WorktreeState::HasExistingPr { pr_number } => WorktreeHandoverDecision::NewChildWorktreeFromPr { pr_number },
    | WorktreeState::NoPrWithPushedBranch => WorktreeHandoverDecision::NewChildWorktreeFromPushedBranch,
    | WorktreeState::NoPrWithUnpushedLocalDiff => match (policy, existing_worktree_handover_safe) {
      | (WorktreePolicy::HandoverOrEscalate, true) => WorktreeHandoverDecision::HandoverExistingWorktree,
      | (WorktreePolicy::HandoverOrEscalate, false) | (WorktreePolicy::EscalateOnly, _) => {
        WorktreeHandoverDecision::EscalatePreservingDiff
      },
    },
    | WorktreeState::NoPrClean => WorktreeHandoverDecision::NewChildWorktreeFromBase,
  }
}

/// 要求操作が自動実行許可範囲内か、禁止操作 5 領域として無条件 `Escalated` とすべきかを判定する。
pub const fn check_action_authority(action: RequestedAction) -> AuthorityDecision {
  match action {
    | RequestedAction::SpawnOrResumeWorker
    | RequestedAction::NormalBranchWork
    | RequestedAction::NormalPrUpdate
    | RequestedAction::RequeueTask => AuthorityDecision::Permitted,
    | RequestedAction::Restricted(restricted) => AuthorityDecision::Escalate(restricted),
  }
}

/// 禁止操作 5 領域を無条件に `AuthorityDecision::Escalate` へ倒す判定関数。
pub const fn check_restricted_action(action: RestrictedAction) -> AuthorityDecision {
  AuthorityDecision::Escalate(action)
}

/// 設定再読込時の `max_workers` 変更が現行 `Busy` ワーカー数を下回らないことを検証する。
pub fn validate_max_workers_reload(pool: &RepoPool, new_max_workers: MaxWorkers) -> Result<(), DomainError> {
  if new_max_workers.as_usize() < pool.busy_count() {
    return Err(DomainError::MaxWorkersShrinkBelowBusy);
  }
  Ok(())
}

/// `validate_max_workers_reload` を検証したうえで `max_workers` を更新し、超過した非稼働スロットを整理する。
pub fn apply_max_workers_reload(pool: &mut RepoPool, new_max_workers: MaxWorkers) -> Result<(), DomainError> {
  validate_max_workers_reload(pool, new_max_workers)?;
  let limit = new_max_workers.as_usize();
  if pool.slots.len() > limit {
    let mut kept: Vec<WorkerSlot> = Vec::new();
    let mut i: usize = 0;
    while i < pool.slots.len() {
      let is_busy = matches!(pool.slots[i].state, WorkerSlotState::Busy | WorkerSlotState::Draining);
      if is_busy {
        kept.push(pool.slots[i].clone());
      }
      i += 1;
    }
    let mut j: usize = 0;
    while j < pool.slots.len() && kept.len() < limit {
      let is_busy = matches!(pool.slots[j].state, WorkerSlotState::Busy | WorkerSlotState::Draining);
      if !is_busy {
        kept.push(pool.slots[j].clone());
      }
      j += 1;
    }
    pool.slots = kept;
  }
  pool.max_workers = new_max_workers;
  Ok(())
}
