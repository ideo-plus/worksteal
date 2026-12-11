//! `FakeHostBudget` の呼び出し記録。

use crate::WorktreePath;

/// `FakeHostBudget` が受けた呼び出し。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCall {
  /// `sample_budget`。
  Budget,
  /// `probe_activities`（1 ティック 1 回の一括観測）。
  Activities(Vec<WorktreePath>),
  /// `probe_activity`。
  Activity(WorktreePath),
}
