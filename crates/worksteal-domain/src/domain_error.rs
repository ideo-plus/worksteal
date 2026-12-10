//! Domain-level validation and transition errors.

/// Error returned by pure domain constructors and transition functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainError {
  /// A numeric identifier was zero where a positive value (`>= 1`) is required.
  ZeroIdentifier,
  /// A monotonically increasing fencing epoch reached `u64::MAX`.
  EpochOverflow,
}
