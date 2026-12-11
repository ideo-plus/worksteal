//! ワーカーとホスト資源の標本。

use worksteal_domain::FencingEpoch;

use crate::{HostBudgetSample, OrcaStatusSample, PortError, RepoId, WorkerId, WorktreeActivity};

/// サンプラーからの入力。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeartbeatInput {
  /// 1 ワーカーの Orca 状態と作業ツリーの活動。`Unknown` ならリースを延長も失効もさせない。
  /// 標本は採った dispatch の世代を持つ（RR37-003）。今のリースと世代が違う標本は判定に使わない。
  WorkerSampled {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象ワーカー。
    worker: WorkerId,
    /// 標本を採った dispatch の世代。
    epoch: FencingEpoch,
    /// Orca の状態。
    status: OrcaStatusSample,
    /// 作業ツリーの活動。
    activity: WorktreeActivity,
  },
  /// ホスト資源の標本（取得失敗なら割当を止める上限値の予算を置く）。
  HostSampled(Result<HostBudgetSample, PortError>),
}
