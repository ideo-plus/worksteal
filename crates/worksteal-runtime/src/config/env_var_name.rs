//! 秘密情報の参照先となる環境変数名（値そのものは保持しない）。

use core::fmt;

/// `[A-Z_][A-Z0-9_]*` 形式を満たす環境変数名。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnvVarName(String);

impl EnvVarName {
  /// 形式を検証して環境変数名を生成する。形式違反なら `None` を返す。
  pub fn parse(raw: &str) -> Option<Self> {
    let mut bytes = raw.bytes();
    let head_ok = bytes.next().is_some_and(|b| b.is_ascii_uppercase() || b == b'_');
    let tail_ok = bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    (head_ok && tail_ok).then(|| Self(raw.to_string()))
  }

  /// 環境変数名を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for EnvVarName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}
