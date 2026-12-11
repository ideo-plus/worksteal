//! `SyncDriver::drive` の結果。

use crate::{ControlReply, FatalError};

/// 1 回の `drive` の結果。
#[derive(Debug, Default)]
pub struct DriveReport {
  /// 応答（処理順）。
  pub replies: Vec<ControlReply>,
  /// 確定の失敗（核は捨てる）。
  pub fatal: Option<FatalError>,
  /// 処理した入力の数。
  pub steps: usize,
}
