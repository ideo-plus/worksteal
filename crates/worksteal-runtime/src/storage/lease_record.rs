//! `leases` 1 行。

use worksteal_domain::{FencingEpoch, TimestampSecs, WorkerKey};

/// 1 リース分の行データ（`worker_id` は同じプールの `worker_slots` で `WorkerKey` に解決済み）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseRecord {
  /// 担当ワーカー。
  pub worker_key: WorkerKey,
  /// `leases.epoch`。
  pub epoch: FencingEpoch,
  /// `leases.effective_activity_at`。
  pub effective_activity_at: TimestampSecs,
  /// `leases.grace_deadline`。
  pub grace_deadline: Option<TimestampSecs>,
}
