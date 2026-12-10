//! リポジトリプール内のワーカー 1 スロットを表すエンティティ。

use crate::{LocalDeque, TaskKey, WorkerKey, WorkerSlotState};

/// ワーカー状態・担当中タスク・ローカル deque を保持するスロット。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSlot {
  /// ワーカー識別キー。
  pub worker_key: WorkerKey,
  /// 現在のスロット状態。
  pub state: WorkerSlotState,
  /// `Busy` または `Draining` 中に担当しているタスクキー。
  pub current_task: Option<TaskKey>,
  /// 当該ワーカー固有のローカル deque。
  pub local_deque: LocalDeque,
}

impl WorkerSlot {
  /// 初期状態 `Idle` のワーカースロットを生成する。
  pub const fn new(worker_key: WorkerKey) -> Self {
    Self { worker_key, state: WorkerSlotState::Idle, current_task: None, local_deque: LocalDeque::new() }
  }
}
