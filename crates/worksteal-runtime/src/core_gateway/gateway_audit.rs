//! ドメインの遷移を伴わないゲートウェイ操作（プールの追加・削除、ワーカー登録、全体設定）の監査記録。

use worksteal_domain::MaxWorkers;

use crate::{RepoId, WorkerId};

/// `PoolCommand` のうち、ドメインのイベントを出さない操作を `audit_events` に残すための記録。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GatewayAudit {
  PoolAdded { repo: RepoId, max_workers: MaxWorkers },
  PoolRemoved { repo: RepoId },
  MaxWorkersReloaded { repo: RepoId, max_workers: MaxWorkers },
  WorkerRegistered { repo: RepoId, worker: WorkerId },
  GlobalPauseChanged { paused: bool },
  HostBudgetChanged { allows_dispatch: bool },
}
