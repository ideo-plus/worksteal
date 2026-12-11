//! Git 作業ツリーの検査・作成・防護の操作口。

use worksteal_domain::FencingEpoch;

use super::{ChildWorktreePlan, PortError, WorktreeInspection, WorktreePath};
use crate::TaskUlid;

/// Git 作業ツリーの操作。
pub trait GitWorktreePort {
  /// 前の担当があるタスクを再割当する前に毎回呼ぶ。`Err` は核が「引き継ぎ不能」と同じに扱う。
  fn inspect_worktree(&mut self, target: &WorktreePath) -> Result<WorktreeInspection, PortError>;
  /// 子作業ツリーを作る。同じ plan の再実行は同じパスを返す（冪等）。
  fn prepare_child_worktree(&mut self, plan: &ChildWorktreePlan) -> Result<WorktreePath, PortError>;
  /// pre-push 防護を設置する（タスクとエポックを埋め込む）。
  fn install_push_guard(
    &mut self,
    worktree: &WorktreePath,
    task: &TaskUlid,
    epoch: FencingEpoch,
  ) -> Result<(), PortError>;
}
