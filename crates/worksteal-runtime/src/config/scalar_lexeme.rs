//! 引用なしスカラーの字句を YAML 1.2 コアスキーマの真偽値・10 進整数として読む。
//!
//! 引用付きスカラーは常に文字列として扱い、`"10"` や `yes` を数値・真偽値へ暗黙変換しない。

use super::yaml_node::YamlScalar;

/// 10 進整数字句の解釈結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IntegerLexeme {
  /// 非負の 10 進整数。
  NonNegative(u64),
  /// 負の 10 進整数（範囲外として扱う）。
  Negative,
  /// `u64` に収まらない 10 進整数。
  Overflow,
  /// 整数の字句ではない。
  NotInteger,
}

/// 引用なしの `true` / `false`（コアスキーマの綴り）だけを真偽値として返す。
pub(crate) fn boolean(scalar: &YamlScalar) -> Option<bool> {
  if !scalar.plain {
    return None;
  }
  match scalar.text.as_str() {
    | "true" | "True" | "TRUE" => Some(true),
    | "false" | "False" | "FALSE" => Some(false),
    | _ => None,
  }
}

/// 引用なしの `[-+]?[0-9]+` を 10 進整数として読む。
pub(crate) fn integer(scalar: &YamlScalar) -> IntegerLexeme {
  if !scalar.plain {
    return IntegerLexeme::NotInteger;
  }
  let text = scalar.text.as_str();
  let (negative, digits) = match text.as_bytes().first() {
    | Some(b'-') => (true, &text[1..]),
    | Some(b'+') => (false, &text[1..]),
    | _ => (false, text),
  };
  if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
    return IntegerLexeme::NotInteger;
  }
  let value = digits.bytes().try_fold(0_u64, |acc, b| acc.checked_mul(10)?.checked_add(u64::from(b - b'0')));
  match (negative, value) {
    | (true, Some(0)) => IntegerLexeme::NonNegative(0),
    | (true, _) => IntegerLexeme::Negative,
    | (false, Some(v)) => IntegerLexeme::NonNegative(v),
    | (false, None) => IntegerLexeme::Overflow,
  }
}
