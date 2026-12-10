//! `RepoPool` の整合条件 `WellFormed` の実行時判定。
//!
//! 判定する条件は Lean の `structure WellFormed`（`verification/lean-aeneas/WorkstealDomainProofs/Invariant/WellFormed.lean`）の
//! 15 フィールドと 1 対 1 に対応する。Lean の `is_well_formed_sound` が「`true` を返したならば `WellFormed`」を保証する。

use crate::issue_set::has_common_issue;
use crate::pool_queries::option_pr_eq;
use crate::{FencingEpoch, IssueNumber, RepoPool, Task, TaskKey, TaskState, WorkerKey, WorkerSlot, WorkerSlotState};

/// リースを保持しうる稼働中のスロット状態（`Busy` / `Draining`）かを返す。
const fn is_leased_state(state: WorkerSlotState) -> bool {
  matches!(state, WorkerSlotState::Busy | WorkerSlotState::Draining)
}

/// `IssueNumber` 列が狭義昇順（整列済み・重複なし）かを返す。
fn is_strictly_ascending(issues: &[IssueNumber]) -> bool {
  let mut i: usize = 1;
  while i < issues.len() {
    if issues[i - 1].get() >= issues[i].get() {
      return false;
    }
    i += 1;
  }
  true
}

/// `Assigned` とリース保持の同値、および `Assigned` の未解決依存なしを返す。
fn lease_matches_state(task: &Task) -> bool {
  let has_lease = task.active_lease.is_some();
  if task.state == TaskState::Assigned { has_lease && task.blocked_by_issues.is_empty() } else { !has_lease }
}

/// タスク単体の条件（`lease_matches_state`、Issue 列の整列と自己依存なし）を返す。
fn task_shape_ok(task: &Task) -> bool {
  lease_matches_state(task)
    && is_strictly_ascending(&task.linked_issues)
    && is_strictly_ascending(&task.blocked_by_issues)
    && !has_common_issue(&task.blocked_by_issues, &task.linked_issues)
}

/// スロットが稼働中で、`target_worker` のワーカーとして `target_task` のタスクを担当しているかを返す。
fn slot_holds_task(slot: &WorkerSlot, target_worker: WorkerKey, target_task: TaskKey) -> bool {
  if slot.worker_key == target_worker
    && is_leased_state(slot.state)
    && let Some(current) = slot.current_task
  {
    return current == target_task;
  }
  false
}

/// いずれかのスロットが稼働中で、`target_worker` のワーカーとして `target_task` のタスクを担当しているかを返す。
fn has_slot_holding_task(pool: &RepoPool, target_worker: WorkerKey, target_task: TaskKey) -> bool {
  let mut s: usize = 0;
  while s < pool.slots.len() {
    if slot_holds_task(&pool.slots[s], target_worker, target_task) {
      return true;
    }
    s += 1;
  }
  false
}

/// タスクのリース（あれば）が自身を指し、`next_epoch` より古い世代で、担当スロットが稼働中かを返す。
fn task_lease_ok(pool: &RepoPool, task: &Task, next_epoch: FencingEpoch) -> bool {
  match task.active_lease {
    | Some(lease) => {
      lease.task_key == task.key
        && lease.epoch.get() < next_epoch.get()
        && has_slot_holding_task(pool, lease.worker_key, task.key)
    },
    | None => true,
  }
}

/// 全タスクが単体の条件とリースの条件を満たすかを返す。
fn all_tasks_ok(pool: &RepoPool, next_epoch: FencingEpoch) -> bool {
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    if !task_shape_ok(&pool.tasks[i]) || !task_lease_ok(pool, &pool.tasks[i], next_epoch) {
      return false;
    }
    i += 1;
  }
  true
}

/// 2 タスクがともに有効リースを持ち、その世代が等しいかを返す。
fn same_lease_epoch(a: &Task, b: &Task) -> bool {
  if let Some(la) = a.active_lease
    && let Some(lb) = b.active_lease
  {
    return la.epoch.get() == lb.epoch.get();
  }
  false
}

/// 異なる 2 タスクの条件（キー・リース世代の重複なし、アクティブ同士の Issue 排他と PR 一意）を返す。
fn tasks_compatible(a: &Task, b: &Task) -> bool {
  if a.key == b.key || same_lease_epoch(a, b) {
    return false;
  }
  if !a.is_active() || !b.is_active() {
    return true;
  }
  if has_common_issue(&a.linked_issues, &b.linked_issues) {
    return false;
  }
  match a.pr_number {
    | Some(pr) => !option_pr_eq(b.pr_number, pr),
    | None => true,
  }
}

/// `tasks[i]` が後続のすべてのタスクと両立するかを返す。
fn task_compatible_with_later(pool: &RepoPool, i: usize) -> bool {
  let mut j: usize = i + 1;
  while j < pool.tasks.len() {
    if !tasks_compatible(&pool.tasks[i], &pool.tasks[j]) {
      return false;
    }
    j += 1;
  }
  true
}

/// すべてのタスクの組が両立するかを返す。
fn all_task_pairs_ok(pool: &RepoPool) -> bool {
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    if !task_compatible_with_later(pool, i) {
      return false;
    }
    i += 1;
  }
  true
}

/// `target_task` のタスクが `target_worker` のワーカーへのリースを持つかを返す。
fn has_task_leased_to(pool: &RepoPool, target_task: TaskKey, target_worker: WorkerKey) -> bool {
  let mut t: usize = 0;
  while t < pool.tasks.len() {
    if pool.tasks[t].key == target_task
      && let Some(lease) = pool.tasks[t].active_lease
      && lease.worker_key == target_worker
    {
      return true;
    }
    t += 1;
  }
  false
}

/// スロットの条件（稼働中なら担当タスクを持ち、担当タスクがあれば稼働中でそのタスクがリースを持つ）を返す。
fn slot_ok(pool: &RepoPool, slot: &WorkerSlot) -> bool {
  match slot.current_task {
    | Some(current) => is_leased_state(slot.state) && has_task_leased_to(pool, current, slot.worker_key),
    | None => !is_leased_state(slot.state),
  }
}

/// `slots[i]` の `WorkerKey` が後続のスロットと重複しないかを返す。
fn worker_key_unique_after(pool: &RepoPool, i: usize) -> bool {
  let mut j: usize = i + 1;
  while j < pool.slots.len() {
    if pool.slots[i].worker_key == pool.slots[j].worker_key {
      return false;
    }
    j += 1;
  }
  true
}

/// 全スロットが条件を満たし、`WorkerKey` が重複しないかを返す。
fn all_slots_ok(pool: &RepoPool) -> bool {
  let mut i: usize = 0;
  while i < pool.slots.len() {
    if !slot_ok(pool, &pool.slots[i]) || !worker_key_unique_after(pool, i) {
      return false;
    }
    i += 1;
  }
  true
}

/// `RepoPool` が `next_epoch` の下で整合条件 `WellFormed` の 15 条件をすべて満たすかを判定する。
pub fn is_well_formed(pool: &RepoPool, next_epoch: FencingEpoch) -> bool {
  pool.slots.len() <= pool.max_workers.as_usize()
    && all_tasks_ok(pool, next_epoch)
    && all_task_pairs_ok(pool)
    && all_slots_ok(pool)
}
