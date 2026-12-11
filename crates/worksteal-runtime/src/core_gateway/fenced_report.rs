//! ワーカーからのフェンシング付き報告。

use worksteal_domain::{FencingEpoch, IssueNumber, TaskKey};

/// 世代番号を検証してから適用する報告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FencedReport {
  /// `verify_fencing_and_complete`。
  Complete {
    /// 対象タスク。
    task: TaskKey,
    /// ワーカーが報告した世代。
    epoch: FencingEpoch,
    /// 閉じたことを観測した Issue。
    closed_issues: Vec<IssueNumber>,
  },
  /// `verify_fencing_and_update_status`。
  UpdateStatus {
    /// 対象タスク。
    task: TaskKey,
    /// ワーカーが報告した世代。
    epoch: FencingEpoch,
  },
}
