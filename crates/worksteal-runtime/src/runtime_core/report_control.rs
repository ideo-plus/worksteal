//! ワーカーからのフェンシング付き報告。

use worksteal_domain::{IssueNumber, PrNumber};

use crate::{RepoId, TaskUlid};

/// 世代は外から来た生の値のまま受け取り、`0` は旧世代として拒否する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportControl {
  /// 作業中の報告（PR を作ったなら紐付ける）。
  ReportStatus {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 報告した世代。
    epoch: u64,
    /// 作った PR。
    pr: Option<PrNumber>,
  },
  /// 完了の報告。
  ReportComplete {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 報告した世代。
    epoch: u64,
    /// 閉じたことを観測した Issue。
    closed_issues: Vec<IssueNumber>,
  },
  /// push 入口の世代の検証（読み取りのみ。拒否は計数する）。
  VerifyEpoch {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 提示された世代。
    epoch: u64,
  },
}
