//! 非負秒数を表す純粋ドメイン時間間隔型。

use crate::DomainError;

/// 非負秒数（タイムアウトやバックオフ間隔に用いる）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DurationSecs(u64);

impl DurationSecs {
  /// 任意の非負秒数から `DurationSecs` を生成する。
  pub const fn new(raw: u64) -> Self {
    Self(raw)
  }

  /// 正の秒数（`>= 1`）を強制して `DurationSecs` を生成する。
  pub const fn new_positive(raw: u64) -> Result<Self, DomainError> {
    if raw == 0 {
      return Err(DomainError::ZeroIdentifier);
    }
    Ok(Self(raw))
  }

  /// 内部の秒数を返す。
  pub const fn get(self) -> u64 {
    self.0
  }

  /// 別の時間間隔を飽和加算する。
  pub const fn saturating_add(self, other: Self) -> Self {
    Self(self.0.saturating_add(other.0))
  }
}
