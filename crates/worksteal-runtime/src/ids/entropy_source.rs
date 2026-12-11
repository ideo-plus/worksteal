//! ULID の乱数部を供給する源（本番は OS、試験は決定的な列）。

use super::UlidError;

/// ULID の乱数部 80 bit（10 バイト）を供給する。
pub trait EntropySource {
  /// `buf` を乱数で埋める。
  fn fill(&mut self, buf: &mut [u8; 10]) -> Result<(), UlidError>;
}
