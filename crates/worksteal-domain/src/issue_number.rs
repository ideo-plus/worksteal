//! GitHub Issue 番号を表す正整数ラッパ。

use crate::DomainError;

/// GitHub Issue 番号（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct IssueNumber(u64);

impl IssueNumber {
  /// `0` を拒否して新しい `IssueNumber` を生成する。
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
}
