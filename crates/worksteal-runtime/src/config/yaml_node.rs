//! 事前走査を通過した YAML 文書の木（アンカー・エイリアス・タグを含まない）。

/// スカラー値と、それが引用なし（plain）で書かれたかどうか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct YamlScalar {
  pub(crate) text: String,
  pub(crate) plain: bool,
}

impl YamlScalar {
  /// YAML 1.2 コアスキーマで null と解決されるかを返す。
  pub(crate) fn is_null(&self) -> bool {
    self.plain && matches!(self.text.as_str(), "" | "~" | "null" | "Null" | "NULL")
  }
}

/// YAML ノード。写像はキーの出現順を保つ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum YamlNode {
  Scalar(YamlScalar),
  Sequence(Vec<YamlNode>),
  Mapping(Vec<(String, YamlNode)>),
}

impl YamlNode {
  /// 型不一致の理由に使うノード種別名を返す。
  pub(crate) fn kind_name(&self) -> &'static str {
    match self {
      | Self::Scalar(scalar) if scalar.is_null() => "null",
      | Self::Scalar(_) => "scalar",
      | Self::Sequence(_) => "sequence",
      | Self::Mapping(_) => "mapping",
    }
  }
}
