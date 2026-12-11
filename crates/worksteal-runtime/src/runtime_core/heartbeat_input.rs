//! ワーカーとホスト資源の標本。

use crate::{HostBudgetSample, OrcaStatusSample, PortError, RepoId, WorkerId, WorktreeActivity};

/// サンプラーからの入力。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartbeatInput {
  /// 1 ワーカーの Orca 状態と作業ツリーの活動。`Unknown` ならリースを延長も失効もさせない。
  WorkerSampled {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象ワーカー。
    worker: WorkerId,
    /// Orca の状態。
    status: OrcaStatusSample,
    /// 作業ツリーの活動。
    activity: WorktreeActivity,
  },
  /// ホスト資源の標本（取得失敗なら割当を止める上限値の予算を置く）。
  HostSampled(Result<HostBudgetSample, PortError>),
}
