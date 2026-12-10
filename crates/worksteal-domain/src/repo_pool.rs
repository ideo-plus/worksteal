//! リポジトリ隔離境界かつ Lean 4 証明対象単位となる `RepoPool` 集約。

use alloc::vec::Vec;

use crate::pool_queries::is_in_any_local_deque;
use crate::{
  DomainError, GlobalPriorityQueue, MaxWorkers, PriorityTier, RepoKey, Task, TaskKey, TaskState, WorkerKey, WorkerSlot,
  WorkerSlotState,
};

/// 1 リポジトリのワーカープール・キュー・タスク集合を隔離管理する集約。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoPool {
  /// 管理対象リポジトリの整数キー。
  pub repo_key: RepoKey,
  /// 同時稼働ワーカー枠上限（`slots.len() <= max_workers`）。
  pub max_workers: MaxWorkers,
  /// リポジトリ固有のワーカースロット一覧（`WorkerKey` 一意）。
  pub slots: Vec<WorkerSlot>,
  /// リポジトリ共有のグローバル優先キュー。
  pub global_queue: GlobalPriorityQueue,
  /// リポジトリに属する全タスク（`TaskKey` 一意）。
  pub tasks: Vec<Task>,
  /// リポジトリ単位の一時停止フラグ。
  pub paused: bool,
}

impl RepoPool {
  /// 空の `RepoPool` を生成する。
  pub const fn new(repo_key: RepoKey, max_workers: MaxWorkers) -> Self {
    Self {
      repo_key,
      max_workers,
      slots: Vec::new(),
      global_queue: GlobalPriorityQueue::new(),
      tasks: Vec::new(),
      paused: false,
    }
  }

  /// 現在の `Busy`（および稼働中 `Draining`）ワーカー数を返す。
  pub fn busy_count(&self) -> usize {
    let mut count: usize = 0;
    let mut i: usize = 0;
    while i < self.slots.len() {
      if matches!(self.slots[i].state, WorkerSlotState::Busy | WorkerSlotState::Draining) {
        count += 1;
      }
      i += 1;
    }
    count
  }

  /// 新しいワーカースロットを登録する（重複および `max_workers` 超過を拒否）。
  pub fn register_worker(&mut self, target_worker: WorkerKey) -> Result<(), DomainError> {
    if self.slots.len() >= self.max_workers.as_usize() {
      return Err(DomainError::WorkerCapacityExceeded);
    }
    let mut i: usize = 0;
    while i < self.slots.len() {
      if self.slots[i].worker_key == target_worker {
        return Err(DomainError::DuplicateWorkerKey);
      }
      i += 1;
    }
    self.slots.push(WorkerSlot::new(target_worker));
    Ok(())
  }

  /// `Faulted` 状態のワーカーを健全性回復後に `Idle` へ戻す。
  pub fn recover_faulted_worker(&mut self, target_worker: WorkerKey) -> Result<(), DomainError> {
    let mut i: usize = 0;
    while i < self.slots.len() {
      if self.slots[i].worker_key == target_worker {
        if self.slots[i].state != WorkerSlotState::Faulted {
          return Err(DomainError::InvalidStateTransition);
        }
        self.slots[i].state = WorkerSlotState::Idle;
        self.slots[i].current_task = None;
        return Ok(());
      }
      i += 1;
    }
    Err(DomainError::WorkerNotFound)
  }

  /// 指定ワーカーの `LocalDeque` へタスクを投入する（タスク存在・`Queued` または `Blocked`・非 `MergeQueueRecovery`・
  /// 非 `Faulted`・全スロット横断重複なしを検証）。
  pub fn enqueue_local_task(&mut self, target_worker: WorkerKey, target_task: TaskKey) -> Result<(), DomainError> {
    let mut slot_idx: Option<usize> = None;
    let mut s: usize = 0;
    while s < self.slots.len() {
      if self.slots[s].worker_key == target_worker {
        slot_idx = Some(s);
      }
      s += 1;
    }
    let Some(target_slot) = slot_idx else {
      return Err(DomainError::WorkerNotFound);
    };
    if self.slots[target_slot].state == WorkerSlotState::Faulted {
      return Err(DomainError::InvalidStateTransition);
    }

    let mut task_idx: Option<usize> = None;
    let mut t: usize = 0;
    while t < self.tasks.len() {
      if self.tasks[t].key == target_task {
        task_idx = Some(t);
      }
      t += 1;
    }
    let Some(found_task) = task_idx else {
      return Err(DomainError::TaskNotFound);
    };
    if !matches!(self.tasks[found_task].state, TaskState::Queued | TaskState::Blocked) {
      return Err(DomainError::InvalidStateTransition);
    }
    // `MergeQueueRecovery` はグローバルキュー上で最優先選択される必要があるため（`REQ-WS-013`）、ローカル配置を拒否する。
    if self.tasks[found_task].effective_priority() == PriorityTier::MergeQueueRecovery {
      return Err(DomainError::InvalidStateTransition);
    }
    if is_in_any_local_deque(self, target_task) {
      return Err(DomainError::DuplicateTaskKey);
    }

    self.global_queue.remove_key(target_task);
    self.slots[target_slot].local_deque.push_unique(target_task);
    Ok(())
  }
}
