//! Orca の配送印を照合した結果。

use super::DispatchId;

/// 起動の冪等印を照合した結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerLookup {
  /// 照合した dispatch。
  Found(DispatchId),
  /// 全件性を保証できるポートが、一覧に印が無いことを確定した。
  Absent,
  /// 一覧に印が見えないが、全件性契約が未確認のため不在を確定できない（Orca 1.4.309 契約①）。
  Unconfirmed,
  /// 停止要求により一覧を読み終える前に中断した。
  Interrupted,
}
