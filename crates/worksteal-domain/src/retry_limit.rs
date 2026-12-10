//! ポイズンピル判定に用いる最大連続失敗・スティール上限（`1..=10`）。

use crate::DomainError;

/// 最大リトライ回数上限（`1..=10`、既定 `3`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RetryLimit(u8);

impl RetryLimit {
  /// 最小上限値。
  pub const MIN: u8 = 1;
  /// 最大上限値。
  pub const MAX: u8 = 10;
  /// 既定の上限値。
  pub const DEFAULT_RAW: u8 = 3;

  /// `1..=10` の範囲を検証して `RetryLimit` を生成する。
  pub const fn new(raw: u8) -> Result<Self, DomainError> {
    if raw < Self::MIN || raw > Self::MAX {
      return Err(DomainError::OutOfRange);
    }
    Ok(Self(raw))
  }

  /// 既定の上限値（`3`）を返す。
  pub const fn default_limit() -> Self {
    Self(Self::DEFAULT_RAW)
  }

  /// 内部の整数値を返す。
  pub const fn get(self) -> u8 {
    self.0
  }
}
