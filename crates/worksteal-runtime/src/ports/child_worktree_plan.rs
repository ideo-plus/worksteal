//! 子作業ツリーの作成計画。

use worksteal_domain::FencingEpoch;

use super::WorktreeBase;
use crate::{RepoId, TaskUlid};

/// 子作業ツリーの作成計画。同じ計画の再実行は同じパスになる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildWorktreePlan {
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// 起点。
  pub base: WorktreeBase,
  /// 担当タスク。
  pub task: TaskUlid,
  /// 担当のエポック。
  pub epoch: FencingEpoch,
}
