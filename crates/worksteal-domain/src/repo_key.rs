//! 管理対象リポジトリを一意に識別する正整数キー。

use crate::DomainError;

/// ランタイムのインターン表が発行する不透明リポジトリキー（`>= 1`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RepoKey(u32);

impl RepoKey {
  /// `0` を拒否して新しい `RepoKey` を生成する。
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
