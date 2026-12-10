//! Minimal bootstrap descriptor verifying unidirectional Shell -> Core wiring.

use worksteal_domain::{DomainError, FencingEpoch, RepoKey};

/// Minimal runtime bootstrap state holding a validated repository key and initial epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeBootstrap {
  repo_key: RepoKey,
  initial_epoch: FencingEpoch,
}

impl RuntimeBootstrap {
  /// Constructs a bootstrap state from raw positive identifiers.
  pub fn new(raw_repo_key: u32, raw_epoch: u64) -> Result<Self, DomainError> {
    let repo_key = RepoKey::new(raw_repo_key)?;
    let initial_epoch = FencingEpoch::new(raw_epoch)?;
    Ok(Self { repo_key, initial_epoch })
  }

  /// Returns the validated repository key.
  pub const fn repo_key(self) -> RepoKey {
    self.repo_key
  }

  /// Returns the initial fencing epoch.
  pub const fn initial_epoch(self) -> FencingEpoch {
    self.initial_epoch
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn runtime_bootstrap_validates_domain_primitives() {
    let boot = RuntimeBootstrap::new(1, 1).expect("valid bootstrap");
    assert_eq!(boot.repo_key().get(), 1);
    assert_eq!(boot.initial_epoch().get(), 1);
    assert_eq!(RuntimeBootstrap::new(0, 1), Err(DomainError::ZeroIdentifier));
  }
}
