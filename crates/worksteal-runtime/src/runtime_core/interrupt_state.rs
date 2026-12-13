//! 旧担当への停止命令の配送状態。

/// 引き継ぎ時に先行する `InterruptWorker` の永続状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptState {
  /// 未配送または再試行待ち。
  Pending,
  /// 停止命令の配送が完了済み。
  Delivered,
  /// 再試行上限または非再試行エラーで終端失敗済み。
  DeadLetter,
}
