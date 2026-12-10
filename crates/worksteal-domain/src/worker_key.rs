//! Orca ワーカーを一意に識別する正整数キー。

use crate::DomainError;

/// ランタイムのインターン表が発行する不透明ワーカーキー（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct WorkerKey(u32);

impl WorkerKey {
  /// `0` を拒否して新しい `WorkerKey` を生成する。
  pub const fn new(raw: u32) -> Result<Self, DomainError> {
    if raw == 0 {
      return Err(DomainError::ZeroIdentifier);
    }
    Ok(Self(raw))
  }

  /// 内部の正整数値を返す。
  pub const fn get(self) -> u32 {
    self.0
  }
}
