//! `getrandom` による OS 乱数源。

use super::{EntropySource, UlidError};

/// OS の暗号論的乱数源（`getrandom`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OsEntropy;

impl EntropySource for OsEntropy {
  fn fill(&mut self, buf: &mut [u8; 10]) -> Result<(), UlidError> {
    getrandom::fill(buf).map_err(|_| UlidError::EntropyUnavailable)
  }
}
