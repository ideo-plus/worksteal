//! 文字列配列・整数配列・千分率フィールドの読み取り。

use super::{IntSpec, MappingReader, checked_integer, string_value};
use crate::config::ConfigErrorCode;
use crate::config::decimal_permille::decimal_to_permille;
use crate::config::validation_context::ValidationContext;
use crate::config::yaml_node::YamlNode;

impl<'n> MappingReader<'n> {
  /// 配列ノードを取り出す。省略は `Ok(None)`。
  fn sequence(&self, ctx: &mut ValidationContext<'_>, key: &str) -> Result<Option<&'n [YamlNode]>, ()> {
    match self.child(key) {
      | None => Ok(None),
      | Some(YamlNode::Sequence(items)) => Ok(Some(items)),
      | Some(other) => {
        ctx.reject(
          ConfigErrorCode::TypeMismatch,
          self.path(key),
          format!("expected a sequence, found {}", other.kind_name()),
        );
        Err(())
      },
    }
  }

  /// 非空文字列の配列を読む。`default` が `None` なら必須、`min_len` 未満は `EmptyCollection`。
  pub(crate) fn text_list(
    &self,
    ctx: &mut ValidationContext<'_>,
    key: &str,
    default: Option<&[&str]>,
    min_len: usize,
  ) -> Option<Vec<String>> {
    self.text_list_with(ctx, key, default, min_len, false)
  }

  /// `text_list` と同じだが、`allow_empty_elements` が真なら空文字の要素を呼び出し側の検証へ渡す。
  pub(crate) fn text_list_with(
    &self,
    ctx: &mut ValidationContext<'_>,
    key: &str,
    default: Option<&[&str]>,
    min_len: usize,
    allow_empty_elements: bool,
  ) -> Option<Vec<String>> {
    let path = self.path(key);
    let values = match self.sequence(ctx, key).ok()? {
      | None => {
        let Some(default) = default else {
          self.missing(ctx, key);
          return None;
        };
        default.iter().map(|s| (*s).to_string()).collect()
      },
      | Some(items) => {
        let mut values = Vec::with_capacity(items.len());
        let mut valid = true;
        for (i, item) in items.iter().enumerate() {
          match item {
            | YamlNode::Scalar(scalar) if !scalar.is_null() => {
              match string_value(ctx, &path.index(i), scalar, allow_empty_elements) {
                | Some(value) => values.push(value),
                | None => valid = false,
              }
            },
            | other => {
              valid = false;
              ctx.reject(
                ConfigErrorCode::TypeMismatch,
                path.index(i),
                format!("expected a string, found {}", other.kind_name()),
              );
            },
          }
        }
        if !valid {
          return None;
        }
        values
      },
    };
    if values.len() < min_len {
      ctx.reject(ConfigErrorCode::EmptyCollection, path, format!("`{key}` needs at least {min_len} element(s)"));
      return None;
    }
    for (i, value) in values.iter().enumerate() {
      ctx.record(&path.index(i), format!("{value:?}"));
    }
    Some(values)
  }

  /// 各要素が `element` の範囲に入る整数配列を読む。空配列は `EmptyCollection`。
  pub(crate) fn integer_list(
    &self,
    ctx: &mut ValidationContext<'_>,
    key: &str,
    default: &[u64],
    element: IntSpec,
  ) -> Option<Vec<u64>> {
    let path = self.path(key);
    let values = match self.sequence(ctx, key).ok()? {
      | None => default.to_vec(),
      | Some(items) => {
        let mut values = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
          let value = match item {
            | YamlNode::Scalar(scalar) if !scalar.is_null() => checked_integer(ctx, &path.index(i), scalar, element),
            | other => {
              ctx.reject(
                ConfigErrorCode::TypeMismatch,
                path.index(i),
                format!("expected an integer, found {}", other.kind_name()),
              );
              None
            },
          };
          values.push(value);
        }
        values.into_iter().collect::<Option<Vec<u64>>>()?
      },
    };
    if values.is_empty() {
      ctx.reject(ConfigErrorCode::EmptyCollection, path, format!("`{key}` must not be empty"));
      return None;
    }
    for (i, value) in values.iter().enumerate() {
      ctx.record(&path.index(i), value.to_string());
    }
    Some(values)
  }

  /// 小数字句を千分率として読み、`min..=max`（千分率）の範囲を検証する。
  pub(crate) fn permille(&self, ctx: &mut ValidationContext<'_>, key: &str, spec: IntSpec) -> Option<u64> {
    let path = self.path(key);
    let value = match self.scalar(ctx, key, "a decimal number").ok()? {
      | None => spec.default?,
      | Some(scalar) => match decimal_to_permille(scalar) {
        | Ok(value) if (spec.min..=spec.max).contains(&value) => value,
        | other => {
          let code = other.err().unwrap_or(ConfigErrorCode::OutOfRange);
          let bounds =
            format!("{}.{:03}..={}.{:03}", spec.min / 1000, spec.min % 1000, spec.max / 1000, spec.max % 1000);
          let message = format!("expected a decimal with at most 3 fraction digits in {bounds}");
          ctx.reject(code, path, message);
          return None;
        },
      },
    };
    ctx.record(&path, format!("permille:{value}"));
    Some(value)
  }
}
