//! Shell ITF リプレイの負対照（旧経路・欠落変異で確実にリプレイが失敗することを確かめるための欠陥注入）。

/// 負対照モード。本番経路は `None`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellFaultMode {
  /// 正常な実装経路。
  None,
  /// シナリオ 1 負対照：不明（`KnowUnknown`）を未起動扱いし、照合前に新世代を起動してしまう旧経路。
  TreatUnknownAsNotStarted,
  /// シナリオ 2 負対照：世代照合が抜けており、遅れた旧世代の結果で現行 DB 確定を上書きする変異。
  DropGenerationCheckOnLateOldResult,
  /// シナリオ 3 負対照：DB 確定後の再起動で確定済み配送を再要求する変異。
  RedeliverAfterCommitOnRestart,
  /// シナリオ 4 負対照：`task-list` 後の停止再確認を削除し、停止要求後も `worker-start` を開始する変異。
  SkipStopRecheckAfterTaskList,
  /// シナリオ 5 負対照：`worker-start` 開始後の停止要求で即終了し、SQLite へ保存しない変異。
  DropCommitOnStopDuringWorkerStart,
}
