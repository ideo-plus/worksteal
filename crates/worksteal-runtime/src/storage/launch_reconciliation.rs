//! 前 Run の照合で確認した、配送 1 件の旧担当。

use crate::{DispatchId, WorktreePath};

/// Orca の照合が判別不能ならこの値を作らず、Run の受け入れを中止する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchReconciliation {
  /// 旧 Run の一覧で未起動を確認した。準備済みの作業ツリーがあれば引き継ぎ検査に残す。
  NotStarted(Option<WorktreePath>),
  /// 旧担当のプロセス終了と起動先を確認した。
  Exited { dispatch: DispatchId, worktree: WorktreePath },
}
