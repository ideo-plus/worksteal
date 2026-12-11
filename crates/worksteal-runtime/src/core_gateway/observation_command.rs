//! GitHub 観測を適用するコマンド。

use worksteal_domain::{DurationSecs, EjectionReason, GitHubObservation, IssueNumber, PrNumber, RetryPolicy, TaskKey};

/// 1 プールへの GitHub 観測の適用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservationCommand {
  /// `apply_github_observation`。
  Apply {
    /// 観測から新しいタスクを作るときのキー。
    new_task_key: TaskKey,
    /// 観測値。
    observation: GitHubObservation,
    /// リポジトリの再試行ポリシー。
    retry_policy: RetryPolicy,
    /// `issue_close_verify_grace_sec`。
    grace: DurationSecs,
  },
  /// `on_merge_queue_entered`。
  MergeQueueEntered {
    /// 対象 PR。
    pr: PrNumber,
  },
  /// `on_merge_queue_merged`。
  MergeQueueMerged {
    /// 対象 PR。
    pr: PrNumber,
    /// 閉じたことを観測した Issue。
    closed_issues: Vec<IssueNumber>,
  },
  /// `on_merge_queue_ejected`。
  MergeQueueEjected {
    /// 対象 PR。
    pr: PrNumber,
    /// 脱落理由。
    reason: EjectionReason,
    /// リポジトリの再試行ポリシー。
    retry_policy: RetryPolicy,
  },
}
