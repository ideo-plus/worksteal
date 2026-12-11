//! Orca ワーカーの外部識別子。

use core::fmt;

use super::IdError;

const MAX_LEN: usize = 128;

/// 検証済みのワーカー ID（1〜128 バイトの表示可能 ASCII、空白・制御文字なし）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkerId(String);

impl WorkerId {
  /// 長さと文字種を検証する。
  pub fn parse(text: &str) -> Result<Self, IdError> {
    let valid = (1..=MAX_LEN).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic());
    if valid { Ok(Self(text.to_string())) } else { Err(IdError::InvalidWorkerId) }
  }

  /// 文字列表現を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for WorkerId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}
