//! 複合ハートビート評価に入力するワーカー観測シグナル。

use crate::OrcaWorkerStatus;

/// Orca 状態・作業ツリー内プロセス・`heavy-queue` 実行有無を束ねた観測値。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositeHeartbeatSignal {
  /// Orca CLI から観測されたワーカー状態。
  pub orca_status: OrcaWorkerStatus,
  /// 当該作業ツリー内に稼働中の子プロセスが存在するか。
  pub has_worktree_process: bool,
  /// 当該ワーカーに関連する `heavy-queue` ジョブが稼働中か。
  pub has_heavy_queue_job: bool,
}
