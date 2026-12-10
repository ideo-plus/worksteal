//! ワーカーに割り当てるモデル名。

use core::fmt;

use super::IdError;
use crate::ModelGlob;

const MAX_BYTES: usize = 256;

/// 検証済みのモデル名（1〜256 バイト）。特定のモデル名は埋め込まず、禁止パターンとの照合で判定する。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelName(String);

impl ModelName {
  /// 長さを検証する（`allowed_models` の要素と同じ上限）。
  pub fn parse(text: &str) -> Result<Self, IdError> {
    if (1..=MAX_BYTES).contains(&text.len()) { Ok(Self(text.to_string())) } else { Err(IdError::InvalidModelName) }
  }

  /// `forbidden_models` のいずれかのパターンに大文字小文字無視で一致するかを返す。
  pub fn is_forbidden_by(&self, forbidden: &[ModelGlob]) -> bool {
    forbidden.iter().any(|glob| glob.matches(&self.0))
  }

  /// 文字列表現を返す。
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for ModelName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}
