//! PR 1 件の観測。

use worksteal_domain::{IssueNumber, ObservedGitHubState, PrNumber, TimestampSecs};

/// GitHub から読んだ PR 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestSnapshot {
  /// PR 番号。
  pub number: PrNumber,
  /// この PR が閉じる Issue。
  pub closing_issues: Vec<IssueNumber>,
  /// Merge Queue から見た状態。
  pub state: ObservedGitHubState,
  /// GitHub 上の最終更新時刻。
  pub updated_at: TimestampSecs,
}
