//! 配送・標本の失敗 1 件の記録（構造化ログ用）。

use crate::{PortErrorKind, TaskUlid};

/// 外部の操作口の呼び出しの失敗 1 件（識別子・固定の名前・所要時間だけ）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortFailure {
  /// 操作口（`orca`・`git`・`notifier`）。
  pub port: &'static str,
  /// 失敗の種類。
  pub kind: PortErrorKind,
  /// 対象タスク。
  pub task: Option<TaskUlid>,
  /// 世代。
  pub epoch: Option<u64>,
  /// 所要時間（ミリ秒）。
  pub duration_ms: u64,
}
