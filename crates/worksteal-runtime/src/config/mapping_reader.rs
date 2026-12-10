//! 1 つの YAML 写像を既知キーの一覧に照らして読み、違反を文脈へ積む読み取り器。
//!
//! 各読み取りメソッドは、違反なら `None` を返して違反を記録し、成功なら正規化値を記録する。
//! 省略されたフィールドには既定値を適用し、その既定値も正規化値として記録する。

mod list_fields;

use super::scalar_lexeme::{self, IntegerLexeme};
use super::validation_context::ValidationContext;
use super::yaml_node::{YamlNode, YamlScalar};
use super::{ConfigErrorCode, FieldPath};

/// 整数フィールドの範囲と既定値（`None` は必須）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct IntSpec {
  pub(crate) min: u64,
  pub(crate) max: u64,
  pub(crate) default: Option<u64>,
}

/// 写像の読み取り器。写像でなかった場合は無効状態になり、子フィールドの欠落を報告しない。
pub(crate) struct MappingReader<'n> {
  entries: &'n [(String, YamlNode)],
  path: FieldPath,
  valid: bool,
}

impl<'n> MappingReader<'n> {
  /// `node` を写像として開き、`allowed` にないキーを `UnknownField` として報告する。
  /// 省略（`None`）は空の写像として扱い、null を含むそれ以外の非写像は型不一致とする。
  pub(crate) fn open(
    ctx: &mut ValidationContext<'_>,
    node: Option<&'n YamlNode>,
    path: FieldPath,
    allowed: &[&str],
  ) -> Self {
    let (entries, valid): (&'n [(String, YamlNode)], bool) = match node {
      | Some(YamlNode::Mapping(entries)) => (entries, true),
      | None => (&[], true),
      | Some(other) => {
        let message = format!("expected a mapping, found {}", other.kind_name());
        ctx.reject(ConfigErrorCode::TypeMismatch, path.clone(), message);
        (&[], false)
      },
    };
    for (key, _) in entries {
      if !allowed.contains(&key.as_str()) {
        ctx.reject(ConfigErrorCode::UnknownField, path.key(key), format!("unknown field `{key}`"));
      }
    }
    Self { entries, path, valid }
  }

  /// 子の節 `key` を写像として開く。値が null の節（`daemon:` だけの行）は省略と同じに扱う。
  pub(crate) fn section(&self, ctx: &mut ValidationContext<'_>, key: &str, allowed: &[&str]) -> Self {
    let node = self.child(key).filter(|node| !matches!(node, YamlNode::Scalar(scalar) if scalar.is_null()));
    let child = Self::open(ctx, node, self.path.key(key), allowed);
    Self { valid: self.valid && child.valid, ..child }
  }

  /// キー `key` の値ノードを返す。
  pub(crate) fn child(&self, key: &str) -> Option<&'n YamlNode> {
    self.entries.iter().find(|(k, _)| k == key).map(|(_, node)| node)
  }

  /// キー `key` のフィールドパスを返す。
  pub(crate) fn path(&self, key: &str) -> FieldPath {
    self.path.key(key)
  }

  /// スカラーを取り出す。省略は `Ok(None)`、スカラー以外・null は型不一致として `Err(())`。
  fn scalar(&self, ctx: &mut ValidationContext<'_>, key: &str, expected: &str) -> Result<Option<&'n YamlScalar>, ()> {
    match self.child(key) {
      | None => Ok(None),
      | Some(YamlNode::Scalar(scalar)) if !scalar.is_null() => Ok(Some(scalar)),
      | Some(other) => {
        ctx.reject(
          ConfigErrorCode::TypeMismatch,
          self.path(key),
          format!("expected {expected}, found {}", other.kind_name()),
        );
        Err(())
      },
    }
  }

  /// 必須フィールド `key` の欠落を報告する。無効状態（親が写像でなかった）では原因の型不一致だけを残す。
  pub(crate) fn missing(&self, ctx: &mut ValidationContext<'_>, key: &str) {
    if self.valid {
      ctx.reject(ConfigErrorCode::MissingField, self.path(key), format!("required field `{key}` is missing"));
    }
  }

  /// 範囲つき 10 進整数を読む。
  pub(crate) fn integer(&self, ctx: &mut ValidationContext<'_>, key: &str, spec: IntSpec) -> Option<u64> {
    let path = self.path(key);
    let value = match self.scalar(ctx, key, "an integer").ok()? {
      | None => {
        let Some(default) = spec.default else {
          self.missing(ctx, key);
          return None;
        };
        default
      },
      | Some(scalar) => checked_integer(ctx, &path, scalar, spec)?,
    };
    ctx.record(&path, value.to_string());
    Some(value)
  }

  /// 真偽値を読む（`yes`・`1`・`"true"` は型不一致）。
  pub(crate) fn boolean(&self, ctx: &mut ValidationContext<'_>, key: &str, default: bool) -> Option<bool> {
    let value = match self.scalar(ctx, key, "a boolean").ok()? {
      | None => default,
      | Some(scalar) => {
        let Some(value) = scalar_lexeme::boolean(scalar) else {
          ctx.reject(
            ConfigErrorCode::TypeMismatch,
            self.path(key),
            format!("expected true or false, found {}", scalar_lexeme::kind_name(scalar)),
          );
          return None;
        };
        value
      },
    };
    ctx.record(&self.path(key), value.to_string());
    Some(value)
  }

  /// 文字列を読む。`default` が `None` なら必須。空文字は `allow_empty` が偽なら拒否、NUL は常に拒否する。
  pub(crate) fn text(
    &self,
    ctx: &mut ValidationContext<'_>,
    key: &str,
    default: Option<&str>,
    allow_empty: bool,
  ) -> Option<String> {
    match self.optional_text(ctx, key, allow_empty)? {
      | Some(value) => Some(value),
      | None => {
        let Some(default) = default else {
          self.missing(ctx, key);
          return None;
        };
        ctx.record(&self.path(key), format!("{default:?}"));
        Some(default.to_string())
      },
    }
  }

  /// 任意の文字列を読む。外側の `None` は違反、内側の `None` は省略を表す。
  pub(crate) fn optional_text(
    &self,
    ctx: &mut ValidationContext<'_>,
    key: &str,
    allow_empty: bool,
  ) -> Option<Option<String>> {
    let Some(scalar) = self.scalar(ctx, key, "a string").ok()? else { return Some(None) };
    let value = string_value(ctx, &self.path(key), scalar, allow_empty)?;
    ctx.record(&self.path(key), format!("{value:?}"));
    Some(Some(value))
  }

  /// 列挙値を読む。
  pub(crate) fn choice<T: Copy + PartialEq>(
    &self,
    ctx: &mut ValidationContext<'_>,
    key: &str,
    default: T,
    choices: &[(&str, T)],
  ) -> Option<T> {
    let Some(scalar) = self.scalar(ctx, key, "a string").ok()? else {
      let name = choices.iter().find(|(_, v)| *v == default).map_or("", |(n, _)| *n);
      ctx.record(&self.path(key), name.to_string());
      return Some(default);
    };
    if let Some(kind) = scalar_lexeme::non_string_kind(scalar) {
      ctx.reject(ConfigErrorCode::TypeMismatch, self.path(key), format!("expected a string, found a plain {kind}"));
      return None;
    }
    let Some((name, value)) = choices.iter().find(|(name, _)| *name == scalar.text) else {
      let names: Vec<&str> = choices.iter().map(|(name, _)| *name).collect();
      let message = format!("value is not one of {}", names.join(", "));
      ctx.reject(ConfigErrorCode::InvalidEnum, self.path(key), message);
      return None;
    };
    ctx.record(&self.path(key), (*name).to_string());
    Some(*value)
  }
}

fn checked_integer(
  ctx: &mut ValidationContext<'_>,
  path: &FieldPath,
  scalar: &YamlScalar,
  spec: IntSpec,
) -> Option<u64> {
  let range = format!("{}..={}", spec.min, spec.max);
  match scalar_lexeme::integer(scalar) {
    | IntegerLexeme::NonNegative(v) if (spec.min..=spec.max).contains(&v) => Some(v),
    | IntegerLexeme::NotInteger => {
      ctx.reject(
        ConfigErrorCode::TypeMismatch,
        path.clone(),
        format!("expected an integer, found {}", scalar_lexeme::kind_name(scalar)),
      );
      None
    },
    | _ => {
      ctx.reject(ConfigErrorCode::OutOfRange, path.clone(), format!("value is outside {range}"));
      None
    },
  }
}

/// 引用の有無にかかわらず文字列として受け付ける。ただし引用なしの真偽値・整数・小数は型不一致とする。
pub(crate) fn string_value(
  ctx: &mut ValidationContext<'_>,
  path: &FieldPath,
  scalar: &YamlScalar,
  allow_empty: bool,
) -> Option<String> {
  if let Some(kind) = scalar_lexeme::non_string_kind(scalar) {
    ctx.reject(ConfigErrorCode::TypeMismatch, path.clone(), format!("expected a string, found a plain {kind}"));
    return None;
  }
  if (!allow_empty && scalar.text.is_empty()) || scalar.text.contains('\0') {
    ctx.reject(ConfigErrorCode::InvalidFormat, path.clone(), "string must be non-empty and must not contain NUL");
    return None;
  }
  Some(scalar.text.clone())
}
