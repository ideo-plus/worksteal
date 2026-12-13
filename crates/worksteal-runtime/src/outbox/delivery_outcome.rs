//! ドライバが 1 行の配送を実行した結果。

use crate::{PortError, StartReceipt, WorktreePath};

/// `Deliver` 要求の実行結果。`Launch` の成功だけが起動した dispatch と作業ツリーを返す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryOutcome {
  /// 作業ツリー準備後の最終判定。
  Prepared { worktree: WorktreePath, permitted: bool },
  /// 新規または既存ワーカーの dispatch が確定した。
  Launched {
    /// dispatch の取得元と、起動前の停止の有無。
    receipt: StartReceipt,
    /// ワーカーに渡した作業ツリー。
    worktree: WorktreePath,
  },
  /// dispatch が確定し、ゲート記録だけが失敗した。dispatch と作業ツリーを保存し、記録のみ再試行する。
  LaunchedUnrecorded {
    /// dispatch と、その ID を得た応答。
    receipt: StartReceipt,
    /// ワーカーに渡した作業ツリー。
    worktree: WorktreePath,
    /// `record_start` の失敗。
    error: PortError,
  },
  /// 起動前の停止。予約した試行を配送回数に含めない。
  Interrupted,
  /// 起動を送信したが応答または照合が未確定。作業ツリーとキーを保持する。
  StartUnconfirmed(WorktreePath),
  /// 送信済みの起動を一覧でまだ確認できない。同じキーで照合を続け、原因があれば 1 回通知する。
  StartStillUnconfirmed(Option<PortError>),
  /// 元の Run の起動印を照合できず、引き継ぎの判定を保留した。試行を消費しない。
  HandoverLookupFailed(PortError),
  /// 起動前の照合で担当の不在を確定できず、起動を送らずに保留した。試行を消費しない。
  StartHeld(PortError),
  /// 元の Run で起動印の不在を確認し、再検査した作業ツリーを安全に引き継げなかった。
  HandoverUnsafe(PortError),
  /// 照合で停止対象の dispatch を特定した。`worker-stop` 実行前に SQLite へ `dispatch` と送信開始マーカーを永続化する。
  StopTargetLocated { dispatch: crate::DispatchId },
  /// 照合で特定した担当の停止・終了を確認できなかった。
  LocatedStopFailed { dispatch: crate::DispatchId, error: PortError },
  /// `worker-stop` が `stop_unknown` を返した。再停止せず `worker-show` による監視へ切り替える。
  StopUnknown { dispatch: crate::DispatchId, error: PortError },
  /// `stop_unknown` 後の `worker-show` 監視でまだ終了を確認できない。
  StopStillUnknown { dispatch: crate::DispatchId },
  /// 中断・通知を届けた。
  Completed,
  /// 配送に失敗した（再試行するかは `PortError::is_retryable` で決まる）。
  Failed(PortError),
}
