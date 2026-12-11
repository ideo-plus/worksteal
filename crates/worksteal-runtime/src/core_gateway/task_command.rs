//! タスク単位の遷移を指示するコマンド。

use worksteal_domain::{DurationSecs, ExternalEscalationCause, IssueNumber, PrNumber, PriorityTier, TaskKey};

use crate::WorkerId;

/// 1 プール内のタスクへの操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskCommand {
  /// `enqueue_task`。
  Enqueue {
    /// 新しいタスクのキー（`MonotonicUlidGenerator` で発行する）。
    key: TaskKey,
    /// 紐付く Issue。
    linked_issues: Vec<IssueNumber>,
    /// 親 Issue。
    parent_issue: Option<IssueNumber>,
    /// 未解決の `blocked by` Issue。
    blocked_by_issues: Vec<IssueNumber>,
    /// 基底優先度。
    priority: PriorityTier,
  },
  /// `link_pr_to_task`。
  LinkPr {
    /// 対象タスク。
    task: TaskKey,
    /// 紐付ける PR。
    pr: PrNumber,
  },
  /// `exclude_task`。
  Exclude {
    /// 対象タスク。
    task: TaskKey,
    /// ラベル由来か。
    by_label: bool,
  },
  /// `unexclude_task`。
  Unexclude {
    /// 対象タスク。
    task: TaskKey,
    /// ラベル由来か。
    by_label: bool,
  },
  /// `reprioritize_task`。
  Reprioritize {
    /// 対象タスク。
    task: TaskKey,
    /// 上書き優先度。
    priority: PriorityTier,
  },
  /// `complete_awaiting_task_manually`。
  CompleteAwaitingManually {
    /// 対象タスク。
    task: TaskKey,
  },
  /// `recover_escalated_task`。
  RecoverEscalated {
    /// 対象タスク。
    task: TaskKey,
  },
  /// `escalate_task`。
  Escalate {
    /// 対象タスク。
    task: TaskKey,
    /// Shell が判定した原因。
    cause: ExternalEscalationCause,
  },
  /// `complete_escalated_task`。
  CompleteEscalated {
    /// 対象タスク。
    task: TaskKey,
  },
  /// `RepoPool::enqueue_local_task`。
  EnqueueLocal {
    /// 投入先ワーカー。
    worker: WorkerId,
    /// 対象タスク。
    task: TaskKey,
  },
  /// `verify_merged_issue_closures`。
  VerifyMergedIssueClosures {
    /// 対象タスク。
    task: TaskKey,
    /// 閉じたことを観測した Issue。
    closed_issues: Vec<IssueNumber>,
    /// `issue_close_verify_grace_sec`。
    grace: DurationSecs,
  },
}
