//! ワーカー起動の配送内容。

use crate::WorkerLaunch;

/// `start_worker` に渡す起動要求と、起動後に `claude-start-gate record-start` を呼ぶか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOrder {
  /// 起動要求。
  pub launch: WorkerLaunch,
  /// ゲート対象のプールなら `true`（起動成功の直後に `record_start` を呼ぶ）。
  pub record_start: bool,
}
