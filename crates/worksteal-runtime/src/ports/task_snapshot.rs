//! 1 タスク分の即時リコンシリエーションの結果。

use worksteal_domain::TimestampSecs;

use super::{ClosedPullRequest, IssueSnapshot, PullRequestSnapshot};

/// 1 タスクに紐づく Issue と PR の観測。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
  /// 取得を始めた時刻。
  pub fetch_started_at: TimestampSecs,
  /// 要求した Issue のうち見つかったもの。
  pub issues: Vec<IssueSnapshot>,
  /// 要求した PR（見つかった場合）。
  pub pull_request: Option<PullRequestSnapshot>,
  /// 未マージで閉じたことが確認された PR（欠落と区別する）。
  pub closed_unmerged_pr: Option<ClosedPullRequest>,
}
