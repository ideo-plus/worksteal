//! ワーカースロットへの操作。

use worksteal_domain::{CompositeHeartbeatSignal, HeartbeatPolicy, RetryPolicy};

use crate::WorkerId;

/// 1 プールのワーカーへの操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerCommand {
  /// `RepoPool::recover_faulted_worker`。
  RecoverFaulted {
    /// 対象ワーカー。
    worker: WorkerId,
  },
  /// `evaluate_heartbeat`。
  EvaluateHeartbeat {
    /// 対象ワーカー。
    worker: WorkerId,
    /// 合成ハートビート。
    signal: CompositeHeartbeatSignal,
    /// リポジトリのハートビートポリシー。
    heartbeat_policy: HeartbeatPolicy,
    /// リポジトリの再試行ポリシー。
    retry_policy: RetryPolicy,
  },
}
