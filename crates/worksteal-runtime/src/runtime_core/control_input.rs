//! 制御ソケットからの操作。

use super::{PoolControl, ReportControl, TaskControl};

/// 運用者・ワーカーからの操作の 3 群。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlInput {
  /// タスクの操作。
  Task(TaskControl),
  /// プール・デーモン全体の操作。
  Pool(PoolControl),
  /// ワーカーからのフェンシング付き報告。
  Report(ReportControl),
}
