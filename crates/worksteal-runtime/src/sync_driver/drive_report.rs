//! `SyncDriver::drive` の結果。

use crate::{ControlReply, FatalError, PortErrorKind, TaskUlid};

/// 1 回の `drive` の結果。
#[derive(Debug, Default)]
pub struct DriveReport {
  /// 応答（処理順）。
  pub replies: Vec<ControlReply>,
  /// 確定の失敗（核は捨てる）。
  pub fatal: Option<FatalError>,
  /// 処理した入力の数。
  pub steps: usize,
  /// 配送の失敗（構造化ログに出す。文面・標準エラーは持たない）。
  pub failures: Vec<PortFailure>,
  /// 停止の要求で、残りの要求を実行せずに打ち切った（配送中だった行は再起動の復旧で出し直す）。
  pub interrupted: bool,
}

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
