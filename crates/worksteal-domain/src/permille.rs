//! 浮動小数点を用いずに比率を表現する千分率型（`0..=1000`）。

use crate::DomainError;

/// 千分率（`0..=1000`、`500` が 50.0% を表す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Permille(u16);

impl Permille {
  /// 最大千分率（100.0%）。
  pub const MAX: u16 = 1000;

  /// `0..=1000` の範囲を検証して `Permille` を生成する。
  pub const fn new(raw: u16) -> Result<Self, DomainError> {
    if raw > Self::MAX {
      return Err(DomainError::OutOfRange);
    }
    Ok(Self(raw))
  }

  /// 内部の千分率値を返す。
  pub const fn get(self) -> u16 {
    self.0
  }
}
