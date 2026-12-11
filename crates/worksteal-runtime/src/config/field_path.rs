//! 違反位置を `repositories[0].allowed_models[1]` 形式で表すフィールドパス。

use core::fmt;

/// 設定ファイル内のフィールド位置。ルートは空文字列で表す。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FieldPath(String);

impl FieldPath {
  /// 文書ルートを指すパスを返す。
  pub const fn root() -> Self {
    Self(String::new())
  }

  /// 写像キー `key` を連結した子パスを返す。
  pub fn key(&self, key: &str) -> Self {
    if self.0.is_empty() { Self(key.to_string()) } else { Self(format!("{}.{key}", self.0)) }
  }

  /// 配列添字 `index` を連結した子パスを返す。
  pub fn index(&self, index: usize) -> Self {
    Self(format!("{}[{index}]", self.0))
  }

  /// 永続化した文字列表現（`as_str` の値）から復元する。
  pub(crate) const fn from_raw(raw: String) -> Self {
    Self(raw)
  }

  /// `repositories[0].max_workers` 形式の文字列表現を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for FieldPath {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if self.0.is_empty() { f.write_str("<root>") } else { f.write_str(&self.0) }
  }
}
