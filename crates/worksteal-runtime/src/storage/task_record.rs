//! `tasks` 1 行と、そのタスクの `task_issues`・`task_blockers`・`leases`。

use worksteal_domain::{
  AttemptCount, IssueNumber, ObservedGitHubState, PrNumber, PriorityTier, TaskKey, TaskState, TimestampSecs,
};

use super::LeaseRecord;

/// 1 タスク分の行データ（列は `Task` のフィールドと 1 対 1）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
  /// `tasks.task_key`。
  pub key: TaskKey,
  /// `task_issues`（`issue_number` 昇順）。
  pub linked_issues: Vec<IssueNumber>,
  /// `tasks.parent_issue`。
  pub parent_issue: Option<IssueNumber>,
  /// `tasks.pr_number`。
  pub pr_number: Option<PrNumber>,
  /// `task_blockers`（`issue_number` 昇順）。
  pub blocked_by_issues: Vec<IssueNumber>,
  /// `tasks.state`。
  pub state: TaskState,
  /// `tasks.priority_tier`。
  pub priority: PriorityTier,
  /// `tasks.override_priority`。
  pub override_priority: Option<PriorityTier>,
  /// `tasks.excluded_locally`。
  pub excluded_locally: bool,
  /// `tasks.excluded_by_label`。
  pub excluded_by_label: bool,
  /// `tasks.pr_updated_at`。
  pub pr_updated_at: Option<TimestampSecs>,
  /// `tasks.pr_merged_at`。
  pub pr_merged_at: Option<TimestampSecs>,
  /// `tasks.unclosed_issue_notified`。
  pub unclosed_issue_notified: bool,
  /// `leases` の行（あれば）。
  pub lease: Option<LeaseRecord>,
  /// `tasks.attempts`。
  pub attempts: AttemptCount,
  /// `tasks.next_retry_at`。
  pub next_retry_at: Option<TimestampSecs>,
  /// `tasks.last_webhook_observed_at`。
  pub last_webhook_observed_at: Option<TimestampSecs>,
  /// `tasks.last_github_updated_at`。
  pub last_github_updated_at: Option<TimestampSecs>,
  /// `tasks.last_observed_github_state`。
  pub last_observed_github_state: Option<ObservedGitHubState>,
}
