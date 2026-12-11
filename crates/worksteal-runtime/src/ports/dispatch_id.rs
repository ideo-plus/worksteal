//! Orca の dispatch ID（`ctx_…`）。

use core::fmt;

use super::BoundaryValueError;

/// 1〜64 文字の ASCII 英数・`_`・`-` からなる Orca の dispatch ID。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DispatchId(String);

impl DispatchId {
  const MAX_LEN: usize = 64;

  /// 形式を検証する。
  pub fn parse(text: &str) -> Result<Self, BoundaryValueError> {
    let valid = !text.is_empty()
      && text.len() <= Self::MAX_LEN
      && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if valid { Ok(Self(text.to_string())) } else { Err(BoundaryValueError::InvalidDispatchId) }
  }

  /// 文字列表現を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for DispatchId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

#[cfg(test)]
mod tests {
  use super::DispatchId;

  #[test]
  fn accepts_orca_shapes_and_rejects_others() {
    assert!(DispatchId::parse("ctx_b6f46e42a280").is_ok());
    assert!(DispatchId::parse(&"a".repeat(64)).is_ok());
    for bad in ["", "ctx 1", "ctx:1", "ctx/1", "ｃｔｘ"] {
      assert!(DispatchId::parse(bad).is_err(), "{bad:?}");
    }
    assert!(DispatchId::parse(&"a".repeat(65)).is_err());
  }
}
