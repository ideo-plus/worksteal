//! タスクの制御操作。

use worksteal_domain::{IssueNumber, PriorityTier, RequestedAction};

use crate::{RepoId, TaskUlid, WorkerId};

/// タスクへの運用操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskControl {
  /// 新しいタスクを投入する（キーは核が発行する）。
  Enqueue {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 紐付く Issue。
    linked_issues: Vec<IssueNumber>,
    /// 親 Issue。
    parent_issue: Option<IssueNumber>,
    /// 未解決の `blocked by`。
    blocked_by_issues: Vec<IssueNumber>,
    /// 基底優先度。
    priority: PriorityTier,
  },
  /// 除外する。
  Exclude {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// 除外を解く。
  Unexclude {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// 優先度を上書きする。
  Reprioritize {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 上書き優先度。
    priority: PriorityTier,
  },
  /// 手動で完了にする（`AwaitingIssueClose` は Q16 の閉じ漏れ後の完了、`Escalated` は対応済みの完了）。
  CompleteTask {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// `Escalated` から戻す。
  RecoverEscalated {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// ワーカーが操作の可否を問う。禁止操作なら `Escalated` にする。
  RequestRestricted {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 要求した操作。
    action: RequestedAction,
  },
  /// ワーカーのローカル両端キューへ積む。
  PushLocal {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 積み先のワーカー。
    worker: WorkerId,
    /// 対象タスク。
    task: TaskUlid,
  },
}
