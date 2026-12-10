//! 有界スロット上限（`1..=64`）。

use crate::{DomainError, MaxWorkers};

/// リポジトリプールまたはキューのスロット上限（`1..=64`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SlotLimit(u16);

impl SlotLimit {
  /// `1..=64` の範囲を検証して `SlotLimit` を生成する。
  pub const fn new(raw: u16) -> Result<Self, DomainError> {
    if raw < MaxWorkers::MIN || raw > MaxWorkers::MAX {
      return Err(DomainError::OutOfRange);
    }
    Ok(Self(raw))
  }

  /// `MaxWorkers` から `SlotLimit` へ変換する。
  pub const fn from_max_workers(limit: MaxWorkers) -> Self {
    Self(limit.get())
  }

  /// 内部の整数値を返す。
  pub const fn get(self) -> u16 {
    self.0
  }
}
