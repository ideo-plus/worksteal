//! 制御ソケットの 13 の `cmd`（検証済みの値だけを持つ）。

use worksteal_domain::{IssueNumber, PrNumber, PriorityTier, RestrictedAction};

use crate::{RepoId, TaskUlid};

/// 要求の中身。`args` の検証はデコードで済ませる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlCommand {
  /// `enqueue`。
  Enqueue {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 紐付く Issue（1〜50 件、重複なし）。
    issues: Vec<IssueNumber>,
    /// 親 Issue。
    parent_issue: Option<IssueNumber>,
    /// 基底優先度（省略は `normal`）。
    priority: PriorityTier,
  },
  /// `exclude`。
  Exclude {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// `unexclude`。
  Unexclude {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// `reprioritize`。
  Reprioritize {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 上書き優先度。
    priority: PriorityTier,
  },
  /// `complete_task`。
  CompleteTask {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// `recover_task`。
  RecoverTask {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
  },
  /// `pause`（`repo` の省略は全体）。
  Pause {
    /// 対象リポジトリ。
    repo: Option<RepoId>,
  },
  /// `resume`（`repo` の省略は全体）。
  Resume {
    /// 対象リポジトリ。
    repo: Option<RepoId>,
  },
  /// `reload`。
  Reload,
  /// `status`（読み取り）。
  Status {
    /// 対象リポジトリ（省略は全体）。
    repo: Option<RepoId>,
  },
  /// `verify_epoch`（読み取り）。
  VerifyEpoch {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 提示された世代。
    epoch: u64,
  },
  /// `report_complete`。
  ReportComplete {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 報告した世代。
    epoch: u64,
  },
  /// `report_status`。
  ReportStatus {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 報告した世代。
    epoch: u64,
    /// 作った PR。
    pr: Option<PrNumber>,
    /// 可否を問う禁止操作（N8）。
    request_action: Option<RestrictedAction>,
  },
}

impl ControlCommand {
  /// 状態を変えない（`--dry-run` のデーモンが答える）`cmd` か。
  pub const fn is_read_only(&self) -> bool {
    matches!(self, Self::Status { .. } | Self::VerifyEpoch { .. })
  }

  /// `cmd` の名前。
  pub const fn name(&self) -> &'static str {
    match self {
      | Self::Enqueue { .. } => "enqueue",
      | Self::Exclude { .. } => "exclude",
      | Self::Unexclude { .. } => "unexclude",
      | Self::Reprioritize { .. } => "reprioritize",
      | Self::CompleteTask { .. } => "complete_task",
      | Self::RecoverTask { .. } => "recover_task",
      | Self::Pause { .. } => "pause",
      | Self::Resume { .. } => "resume",
      | Self::Reload => "reload",
      | Self::Status { .. } => "status",
      | Self::VerifyEpoch { .. } => "verify_epoch",
      | Self::ReportComplete { .. } => "report_complete",
      | Self::ReportStatus { .. } => "report_status",
    }
  }
}
