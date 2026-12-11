//! ドライバが 1 行の配送を実行した結果。

use crate::{DispatchId, PortError, WorktreePath};

/// `Deliver` 要求の実行結果。`Launch` の成功だけが起動した dispatch と作業ツリーを返す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryOutcome {
  /// ワーカーを起動した。
  Launched {
    /// Orca が返した dispatch。
    dispatch: DispatchId,
    /// ワーカーに渡した作業ツリー。
    worktree: WorktreePath,
  },
  /// 中断・通知を届けた。
  Completed,
  /// 配送に失敗した（再試行するかは `PortError::is_retryable` で決まる）。
  Failed(PortError),
}
