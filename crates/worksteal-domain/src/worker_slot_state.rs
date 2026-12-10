//! ワーカースロットの稼働状態。

/// リポジトリプール内の各ワーカースロット状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerSlotState {
  /// 空き状態（次タスクの割当・スティーリングが可能）。
  Idle,
  /// タスクを実行中（有効な `Lease` を保持）。
  Busy,
  /// `pause` 指示を受け稼働中タスクの完了を待機中（新規割当停止）。
  Draining,
  /// ハートビート失効または fast-fail により異常停止と判定された状態。
  Faulted,
}
