//! Shell ITF リプレイの実ランタイム負対照モード。
//!
//! 負対照 ①②③⑤ は Quint ミュータント反例 ITF を無改変の実ドライバ（`None`）へ流して実ランタイムとの
//! 不一致を検出し、負対照 ④ は実 `SyncDriver::drive_until` の停止同期点を外した旧経路（`SkipStopRecheckAfterTaskList`）でも検証する。

/// 実ランタイム側の停止同期点制御モード。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellFaultMode {
  /// 正常な実装経路。
  None,
  /// シナリオ 4 実ランタイム負対照：`task-list` 完了後の停止再確認を外し、実 `SyncDriver` が `worker-start` まで進む旧経路。
  SkipStopRecheckAfterTaskList,
}
