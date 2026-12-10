//! タスクごとの連続失敗・スティール回数と次回再試行時刻。

use crate::{AttemptCount, TimestampSecs};

/// 個別タスクのリトライ追跡状態（ポリシー本体は外部参照で渡す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryTracker {
  /// 連続失敗・スティール回数。
  pub attempts: AttemptCount,
  /// `Cooldown` 解除予定時刻。
  pub next_retry_at: Option<TimestampSecs>,
}

impl RetryTracker {
  /// 初期状態（`attempts = 0`, `next_retry_at = None`）を生成する。
  pub const fn new() -> Self {
    Self { attempts: AttemptCount::zero(), next_retry_at: None }
  }

  /// 正常完了または手動復帰時に失敗回数と待機時刻をリセットする。
  pub const fn reset(&mut self) {
    self.attempts = AttemptCount::zero();
    self.next_retry_at = None;
  }
}

impl Default for RetryTracker {
  fn default() -> Self {
    Self::new()
  }
}
