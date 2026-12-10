//! `worker_slots` 1 行と、そのスロットの `local_deques`。

use worksteal_domain::{TaskKey, WorkerKey, WorkerSlotState};

use crate::WorkerId;

/// 1 ワーカースロット分の行データ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotRecord {
  /// `worker_slots.worker_id`。
  pub worker_id: WorkerId,
  /// `worker_slots.worker_key`（プール横断で一意）。
  pub worker_key: WorkerKey,
  /// `worker_slots.state`。
  pub state: WorkerSlotState,
  /// `worker_slots.current_task`。
  pub current_task: Option<TaskKey>,
  /// `local_deques`（`seq` 順）。
  pub local_deque: Vec<TaskKey>,
}
