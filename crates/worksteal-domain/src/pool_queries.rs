//! `RepoPool` に対する読み取り専用インデックス検索および排他性検査ヘルパ。

use alloc::vec::Vec;

use crate::issue_set::has_common_issue;
use crate::{IssueNumber, PrNumber, PriorityTier, RepoPool, TaskKey, TaskState, WorkerKey, WorkerSlotState};

/// `TaskKey` に対応するタスクのインデックスを検索する。
pub fn find_task_index(pool: &RepoPool, target_task: TaskKey) -> Option<usize> {
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    if pool.tasks[i].key == target_task {
      return Some(i);
    }
    i += 1;
  }
  None
}

/// `Option<PrNumber>` と `PrNumber` の等価性を未解釈 `Option::eq` 公理なしで判定する。
pub const fn option_pr_eq(a: Option<PrNumber>, b: PrNumber) -> bool {
  match a {
    | Some(p) => p.get() == b.get(),
    | None => false,
  }
}

/// `PrNumber` に紐付くアクティブタスクのインデックスを検索する。
pub fn find_active_task_index_by_pr(pool: &RepoPool, target_pr: PrNumber) -> Option<usize> {
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    if pool.tasks[i].is_active() && option_pr_eq(pool.tasks[i].pr_number, target_pr) {
      return Some(i);
    }
    i += 1;
  }
  None
}

/// `WorkerKey` に対応するワーカースロットのインデックスを検索する。
pub fn find_slot_index(pool: &RepoPool, target_worker: WorkerKey) -> Option<usize> {
  let mut i: usize = 0;
  while i < pool.slots.len() {
    if pool.slots[i].worker_key == target_worker {
      return Some(i);
    }
    i += 1;
  }
  None
}

/// `pool.tasks` に同一 `TaskKey` が既に存在するかを判定する。
pub fn has_duplicate_task_key(pool: &RepoPool, target_task: TaskKey) -> bool {
  find_task_index(pool, target_task).is_some()
}

/// 除外対象 `ignore_idx` 以外のアクティブタスクと `linked_issues` が交わるかを判定する。
pub fn has_active_issue_conflict(pool: &RepoPool, linked_issues: &[IssueNumber], ignore_idx: Option<usize>) -> bool {
  if linked_issues.is_empty() {
    return false;
  }
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    let skip = match ignore_idx {
      | Some(idx) => idx == i,
      | None => false,
    };
    if !skip && pool.tasks[i].is_active() && has_common_issue(&pool.tasks[i].linked_issues, linked_issues) {
      return true;
    }
    i += 1;
  }
  false
}

/// 除外対象 `ignore_idx` 以外のアクティブタスクに同一 `PrNumber` が紐付いているかを判定する。
pub fn has_active_pr_conflict(pool: &RepoPool, target_pr: PrNumber, ignore_idx: Option<usize>) -> bool {
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    let skip = match ignore_idx {
      | Some(idx) => idx == i,
      | None => false,
    };
    if !skip && pool.tasks[i].is_active() && option_pr_eq(pool.tasks[i].pr_number, target_pr) {
      return true;
    }
    i += 1;
  }
  false
}

/// いずれかのワーカーの `LocalDeque` が `target_task` を保持しているかを判定する。
pub fn is_in_any_local_deque(pool: &RepoPool, target_task: TaskKey) -> bool {
  let mut found = false;
  let mut i: usize = 0;
  while i < pool.slots.len() {
    let mut j: usize = 0;
    while j < pool.slots[i].local_deque.entries.len() {
      if pool.slots[i].local_deque.entries[j] == target_task {
        found = true;
      }
      j += 1;
    }
    i += 1;
  }
  found
}

/// 全ワーカーの `LocalDeque` から `target_task` を取り除く。
pub fn remove_from_all_local_deques(pool: &mut RepoPool, target_task: TaskKey) {
  let mut i: usize = 0;
  while i < pool.slots.len() {
    pool.slots[i].local_deque.remove_key(target_task);
    i += 1;
  }
}

/// 実効優先度が `MergeQueueRecovery` のローカル在籍タスクを `LocalDeque` から外し、`Queued` ならグローバルキューへ
/// 移管する（`REQ-WS-013`：リカバリタスクはグローバルキュー上で最優先選択される）。
pub fn promote_local_recovery_to_global(pool: &mut RepoPool, task_idx: usize) {
  let task_key = pool.tasks[task_idx].key;
  if pool.tasks[task_idx].effective_priority() != PriorityTier::MergeQueueRecovery
    || !is_in_any_local_deque(pool, task_key)
  {
    return;
  }
  remove_from_all_local_deques(pool, task_key);
  if pool.tasks[task_idx].state == TaskState::Queued {
    pool.global_queue.push_unique(task_key);
  }
}

/// `Queued` へ戻るタスクを再投入する。`MergeQueueRecovery` 以外でローカル在籍中のものは `LocalDeque` に残し、
/// それ以外（`MergeQueueRecovery` を含む）はローカル在籍を解いて `GlobalPriorityQueue` へ投入する（`REQ-WS-013`）。
pub fn requeue_runnable_task(pool: &mut RepoPool, task_idx: usize) {
  let task_key = pool.tasks[task_idx].key;
  let is_recovery = pool.tasks[task_idx].effective_priority() == PriorityTier::MergeQueueRecovery;
  if !is_recovery && is_in_any_local_deque(pool, task_key) {
    return;
  }
  remove_from_all_local_deques(pool, task_key);
  pool.global_queue.push_unique(task_key);
}

/// 指定ワーカーのリースを解放して `Idle` へ戻す。
pub fn release_worker_slot(pool: &mut RepoPool, target_worker: WorkerKey) {
  if let Some(slot_idx) = find_slot_index(pool, target_worker) {
    pool.slots[slot_idx].state = WorkerSlotState::Idle;
    pool.slots[slot_idx].current_task = None;
  }
}

/// ワーカーの `LocalDeque` 残タスクをすべて `GlobalPriorityQueue` へ移管する。
pub fn spill_local_deque_to_global(pool: &mut RepoPool, slot_idx: usize) {
  let drained: Vec<TaskKey> = pool.slots[slot_idx].local_deque.drain_all();
  let mut i: usize = 0;
  while i < drained.len() {
    pool.global_queue.push_unique(drained[i]);
    i += 1;
  }
}
