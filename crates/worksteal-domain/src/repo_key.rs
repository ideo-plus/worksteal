//! Opaque positive integer key identifying a managed repository.

use crate::DomainError;

/// Opaque repository key (`>= 1`) issued by the runtime interner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepoKey(u32);

impl RepoKey {
  /// Creates a new `RepoKey`, rejecting `0`.
  pub const fn new(raw: u32) -> Result<Self, DomainError> {
    if raw == 0 {
      return Err(DomainError::ZeroIdentifier);
    }
    Ok(Self(raw))
  }

  /// Returns the underlying positive integer value.
  pub const fn get(self) -> u32 {
    self.0
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn repo_key_rejects_zero() {
    assert_eq!(RepoKey::new(0), Err(DomainError::ZeroIdentifier));
  }

  #[test]
  fn repo_key_accepts_positive() {
    let key = RepoKey::new(7).expect("positive repo key");
    assert_eq!(key.get(), 7);
  }
}
