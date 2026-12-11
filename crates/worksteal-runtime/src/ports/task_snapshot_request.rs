//! 1 タスク分の即時リコンシリエーションの要求。

use worksteal_domain::{IssueNumber, PrNumber};

use crate::RepoId;

/// 1 タスクに紐づく Issue と PR の取得要求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshotRequest {
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// タスクの linked issue。
  pub issues: Vec<IssueNumber>,
  /// タスクの PR。
  pub pr: Option<PrNumber>,
}
