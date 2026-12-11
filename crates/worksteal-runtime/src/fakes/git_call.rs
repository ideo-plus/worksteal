//! `FakeGitWorktree` の呼び出し記録。

use worksteal_domain::FencingEpoch;

use crate::{ChildWorktreePlan, TaskUlid, WorktreePath};

/// `FakeGitWorktree` が受けた呼び出し。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitCall {
  /// `inspect_worktree`。
  Inspect(WorktreePath),
  /// `prepare_child_worktree`。
  PrepareChild(ChildWorktreePlan),
  /// `install_push_guard`。
  InstallGuard {
    /// 対象の作業ツリー。
    worktree: WorktreePath,
    /// 担当タスク。
    task: TaskUlid,
    /// 担当のエポック。
    epoch: FencingEpoch,
  },
}
