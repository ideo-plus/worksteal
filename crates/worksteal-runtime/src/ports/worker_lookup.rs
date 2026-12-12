//! Orca の配送印を照合した結果。

use super::DispatchId;

/// 起動の冪等印を照合した結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerLookup {
  /// 照合した dispatch。
  Found(DispatchId),
  /// 完全な一覧に印がない。
  Absent,
  /// 停止要求により一覧を読み終える前に中断した。
  Interrupted,
}
