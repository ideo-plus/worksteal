//! 文字列識別子の検証とインターン表の失敗理由。

use core::fmt;

/// `RepoId`・`WorkerId`・`ModelName`・`IdempotencyKey` の検証と `KeyInternTable` の失敗理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
  /// `owner/repo` 形式（各部は空でない `[A-Za-z0-9._-]`）ではない。
  InvalidRepoId,
  /// 1〜128 バイトの表示可能 ASCII ではない。
  InvalidWorkerId,
  /// 1〜256 バイトではない。
  InvalidModelName,
  /// 1〜512 バイトの表示可能 ASCII（空白なし）ではない。
  InvalidIdempotencyKey,
  /// 整数キーの空間（`1..=u32::MAX`）を使い切った。
  KeySpaceExhausted,
  /// 同じ識別子またはキーが既に別の対応で登録されている。
  ConflictingMapping {
    /// 衝突した識別子。
    id: String,
  },
}

impl fmt::Display for IdError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::InvalidRepoId => f.write_str("repository id must be `owner/repo` with [A-Za-z0-9._-] parts"),
      | Self::InvalidWorkerId => f.write_str("worker id must be 1..=128 printable ASCII bytes"),
      | Self::InvalidModelName => f.write_str("model name must be 1..=256 bytes"),
      | Self::InvalidIdempotencyKey => f.write_str("idempotency key must be 1..=512 printable ASCII bytes"),
      | Self::KeySpaceExhausted => f.write_str("integer key space is exhausted"),
      | Self::ConflictingMapping { id } => write!(f, "`{id}` conflicts with an existing key mapping"),
    }
  }
}

impl std::error::Error for IdError {}
