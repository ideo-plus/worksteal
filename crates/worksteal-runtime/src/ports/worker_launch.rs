//! ワーカー起動の要求。

use worksteal_domain::{FencingEpoch, IssueNumber, PrNumber};

use super::WorktreeAssignment;
use crate::{IdempotencyKey, ModelName, RepoId, TaskUlid, WorkerId};

/// ワーカー起動の要求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerLaunch {
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// Orca 側のリポジトリ識別子。
  pub orca_repo_id: String,
  /// 起動するワーカー。
  pub worker: WorkerId,
  /// 担当タスク。
  pub task: TaskUlid,
  /// 担当のエポック。
  pub epoch: FencingEpoch,
  /// 担当タスクの Issue（起動指示文に番号だけを書く）。
  pub issues: Vec<IssueNumber>,
  /// 担当タスクに紐付いた PR。
  pub pr: Option<PrNumber>,
  /// 再開（`ResumeWorker`）か。
  pub resume: bool,
  /// 使うモデル。
  pub model: ModelName,
  /// 作業ツリー。
  pub worktree: WorktreeAssignment,
  /// 冪等キー。同じキーの再要求は同じ dispatch を返す。
  pub idempotency_key: IdempotencyKey,
}
