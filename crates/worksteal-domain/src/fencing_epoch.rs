//! Monotonically increasing fencing epoch used to reject stale worker updates.

use crate::DomainError;

/// Strictly positive (`>= 1`) fencing epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FencingEpoch(u64);

impl FencingEpoch {
  /// Creates a new `FencingEpoch`, rejecting `0`.
  pub const fn new(raw: u64) -> Result<Self, DomainError> {
    if raw == 0 {
      return Err(DomainError::ZeroIdentifier);
    }
    Ok(Self(raw))
  }

  /// Returns the underlying integer value.
  pub const fn get(self) -> u64 {
    self.0
  }

  /// Computes the next epoch without overflowing `u64::MAX`.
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
