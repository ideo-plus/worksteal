//! Outbox の配送 1 件を識別する冪等キー。

use core::fmt;

use crate::IdError;

/// 1〜512 バイトの表示可能 ASCII（空白を含まない）の冪等キー。
///
/// Outbox の主キーと同じ値で、`spawn:owner/repo:<ULID>:<epoch>` のような形をとる。
/// 上限は、GitHub の最長名（owner 39・repo 100）と最長の理由コード、`u64`・`usize` の最大値を
/// 並べた通知のキー（258 バイト）を余裕をもって収める。
/// 外部アダプタはこの値で再送を見分け、同じキーの要求に同じ結果を返す。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
  const MAX_LEN: usize = 512;

  /// 形式を検証する。
  pub fn parse(text: &str) -> Result<Self, IdError> {
    let valid = !text.is_empty() && text.len() <= Self::MAX_LEN && text.bytes().all(|b| b.is_ascii_graphic());
    if valid { Ok(Self(text.to_string())) } else { Err(IdError::InvalidIdempotencyKey) }
  }

  /// 文字列表現を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for IdempotencyKey {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

#[cfg(test)]
mod tests {
  use super::IdempotencyKey;

  #[test]
  fn accepts_outbox_key_shapes() {
    for key in [
      "spawn:owner/repo:01ARZ3NDEKTSV4RRFFQ69G5FAV:3",
      "notify:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:RestrictedAction:CiWorkflowChangeApproval:7:0",
    ] {
      assert_eq!(IdempotencyKey::parse(key).expect("valid").as_str(), key);
    }
  }

  #[test]
  fn rejects_empty_whitespace_non_ascii_and_oversized() {
    for key in ["", "a b", "キー", "a\n"] {
      assert!(IdempotencyKey::parse(key).is_err(), "{key:?}");
    }
    assert!(IdempotencyKey::parse(&"k".repeat(512)).is_ok());
    assert!(IdempotencyKey::parse(&"k".repeat(513)).is_err());
  }
}
