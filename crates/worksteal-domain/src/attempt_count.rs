//! タスクの連続失敗・スティール回数を追跡する飽和カウンタ。

use crate::RetryLimit;

/// 連続失敗・スティール回数（`0..=u8::MAX`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AttemptCount(u8);

/// `AttemptCount` の互換別名。
pub type RetryCount = AttemptCount;

impl AttemptCount {
  /// 初期値 `0` を返す。
  pub const fn zero() -> Self {
    Self(0)
  }

  /// 生の `u8` 値から `AttemptCount` を構築する。
  pub const fn new(raw: u8) -> Self {
    Self(raw)
  }

  /// 内部の整数値を返す。
  pub const fn get(self) -> u8 {
    self.0
  }

  /// オーバーフローせず `1` 加算した値を返す。
  pub const fn saturating_increment(self) -> Self {
    Self(self.0.saturating_add(1))
  }

  /// 指定された `RetryLimit` に到達または超過しているかを返す。
  pub const fn reached_limit(self, limit: RetryLimit) -> bool {
    self.0 >= limit.get()
  }
}
