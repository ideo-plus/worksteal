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
  /// ワーカーを起動したが、ゲートへの起動の記録（`record_start`）だけが失敗した。dispatch と作業ツリーは記録し、
  /// 行は失敗として再試行する（再配送の起動は冪等キーで同じ dispatch に重なり、記録をやり直す）。
  LaunchedUnrecorded {
    /// dispatch と、その ID を得た応答。
    receipt: crate::StartReceipt,
    /// ワーカーに渡した作業ツリー。
    worktree: WorktreePath,
    /// `record_start` の失敗。
    error: PortError,
  },
  /// 起動前の停止。予約した試行を配送回数に含めない。
  Interrupted,
  /// 起動を送信したが応答または照合が未確定。作業ツリーとキーを保持する。
  StartUnconfirmed(WorktreePath),
  /// 完全な照合の結果、該当する起動がなかった。
  StartAbsent,
  /// 中断・通知を届けた。
  Completed,
  /// 配送に失敗した（再試行するかは `PortError::is_retryable` で決まる）。
  Failed(PortError),
}
