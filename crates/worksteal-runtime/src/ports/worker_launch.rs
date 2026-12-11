//! ワーカー起動の要求。

use worksteal_domain::FencingEpoch;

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
  /// 再開（`ResumeWorker`）か。
  pub resume: bool,
  /// 使うモデル。
  pub model: ModelName,
  /// 作業ツリー。
  pub worktree: WorktreeAssignment,
  /// 冪等キー。同じキーの再要求は同じ dispatch を返す。
  pub idempotency_key: IdempotencyKey,
}
