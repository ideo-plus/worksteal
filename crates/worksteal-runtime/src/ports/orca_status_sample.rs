//! Orca から読んだワーカー状態。

use worksteal_domain::OrcaWorkerStatus;

/// Orca のワーカー状態。語彙に当てはまらない値は `Unknown` で、核はこのときハートビートを評価しない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrcaStatusSample {
  /// 既知の状態。
  Known(OrcaWorkerStatus),
  /// 語彙に当てはまらない状態。
  Unknown,
}
