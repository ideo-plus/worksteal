//! Orca ワーカーの状態の読み取り口（`worker-show`）。観測モードが持てる Orca の操作はこれだけ。

use super::{DispatchId, OrcaStatusSample, PortError};

/// Orca ワーカーの状態を読む。読み取り専用であり続けること（書き込みの操作を足すと、観測モードが型の上で
/// 書き込みを持たないという保証が崩れる）。
pub trait OrcaStatusPort {
  /// 状態を読む。語彙に当てはまらない値は `OrcaStatusSample::Unknown` にする。
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError>;
}
