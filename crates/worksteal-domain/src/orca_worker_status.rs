//! Orca 側で観測されたワーカー実行状態。

/// 複合ハートビート評価に入力する Orca ワーカー状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrcaWorkerStatus {
  /// 実行中。
  Working,
  /// アイドル待機中。
  Idle,
  /// 完了報告済みまたはターン終了状態。
  Completed,
  /// プロセス異常終了またはエラー状態。
  Errored,
  /// クォータ上限（HTTP 429 含む）により一時停止中。
  QuotaPaused,
}
