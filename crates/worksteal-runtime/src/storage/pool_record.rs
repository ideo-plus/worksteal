//! `repo_state` 1 行と、そのプールに属する行。

use worksteal_domain::{MaxWorkers, RepoKey, TaskKey};

use super::{SlotRecord, TaskRecord};
use crate::RepoId;

/// 1 プール分の行データ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolRecord {
  /// `repo_state.repo_id`。
  pub repo_id: RepoId,
  /// `repo_state.repo_key`。
  pub repo_key: RepoKey,
  /// `repo_state.max_workers`。
  pub max_workers: MaxWorkers,
  /// `repo_state.paused`。
  pub paused: bool,
  /// `worker_slots`（`slot_order` 順）。
  pub slots: Vec<SlotRecord>,
  /// `global_queue_entries`（`seq` 順）。
  pub global_queue: Vec<TaskKey>,
  /// `tasks`（`task_order` 順）。
  pub tasks: Vec<TaskRecord>,
}
