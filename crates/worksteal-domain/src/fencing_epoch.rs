//! 旧ワーカーからの遅延更新を拒否するための単調増加フェンシング世代番号。

use crate::DomainError;

/// 正整数（`>= 1`）の単調増加フェンシングトークン。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FencingEpoch(u64);

impl FencingEpoch {
  /// `0` を拒否して新しい `FencingEpoch` を生成する。
  pub const fn new(raw: u64) -> Result<Self, DomainError> {
    if raw == 0 {
      return Err(DomainError::ZeroIdentifier);
    }
    Ok(Self(raw))
  }

  /// 内部の正整数値を返す。
  pub const fn get(self) -> u64 {
    self.0
  }

  /// `u64::MAX` を超えない範囲で次の世代番号を算出する。
  pub const fn checked_next(self) -> Result<Self, DomainError> {
    match self.0.checked_add(1) {
      | Some(next) => Ok(Self(next)),
      | None => Err(DomainError::EpochOverflow),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn fencing_epoch_rejects_zero_and_overflow() {
    assert_eq!(FencingEpoch::new(0), Err(DomainError::ZeroIdentifier));
    let max = FencingEpoch::new(u64::MAX).expect("max epoch");
    assert_eq!(max.checked_next(), Err(DomainError::EpochOverflow));
  }

  #[test]
  fn fencing_epoch_increments_monotonically() {
    let first = FencingEpoch::new(1).expect("first epoch");
    let second = first.checked_next().expect("second epoch");
    assert_eq!(second.get(), 2);
  }
}
