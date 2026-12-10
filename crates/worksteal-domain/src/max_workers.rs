//! リポジトリプールあたりの最大同時ワーカー数（`1..=64`）。

use crate::DomainError;

/// リポジトリ単位の有界最大ワーカー数（`1..=64`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MaxWorkers(u16);

impl MaxWorkers {
  /// 最小許容値。
  pub const MIN: u16 = 1;
  /// 最大許容値。
  pub const MAX: u16 = 64;

  /// `1..=64` の範囲を検証して `MaxWorkers` を生成する。
  pub const fn new(raw: u16) -> Result<Self, DomainError> {
    if raw < Self::MIN || raw > Self::MAX {
      return Err(DomainError::OutOfRange);
    }
    Ok(Self(raw))
  }

  /// 内部の整数値を返す。
  pub const fn get(self) -> u16 {
    self.0
  }

  /// `usize` 表現を返す。
  pub const fn as_usize(self) -> usize {
    self.0 as usize
  }
}
