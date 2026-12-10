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

/// 引用なしスカラーが YAML 1.2 コアスキーマで文字列以外へ解決される場合、その種別名を返す。
pub(crate) fn non_string_kind(scalar: &YamlScalar) -> Option<&'static str> {
  if scalar.is_null() {
    Some("null")
  } else if boolean(scalar).is_some() {
    Some("boolean")
  } else if scalar.plain && is_core_number(&scalar.text) {
    Some("number")
  } else {
    None
  }
}

/// 違反メッセージに使うスカラーの種別名（値そのものは含めない）。
pub(crate) fn kind_name(scalar: &YamlScalar) -> &'static str {
  match non_string_kind(scalar) {
    | Some("null") => "null",
    | Some("boolean") => "a plain boolean",
    | Some(_) => "a plain number",
    | None if scalar.plain => "a plain string",
    | None => "a quoted string",
  }
}

/// コアスキーマの int（10 進・`0o`・`0x`）または float（`.inf`・`.nan` を含む）の字句かを返す。
pub(crate) fn is_core_number(text: &str) -> bool {
  let digits = |s: &str, radix: u32| !s.is_empty() && s.chars().all(|c| c.is_digit(radix));
  if let Some(octal) = text.strip_prefix("0o") {
    return digits(octal, 8);
  }
  if let Some(hex) = text.strip_prefix("0x") {
    return digits(hex, 16);
  }
  if matches!(text, ".nan" | ".NaN" | ".NAN") {
    return true;
  }
  let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
  if matches!(unsigned, ".inf" | ".Inf" | ".INF") {
    return true;
  }
  let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
    | Some(pos) => (&unsigned[..pos], Some(&unsigned[pos + 1..])),
    | None => (unsigned, None),
  };
  let mantissa_ok = match mantissa.split_once('.') {
    | Some(("", fraction)) => digits(fraction, 10),
    | Some((whole, fraction)) => digits(whole, 10) && (fraction.is_empty() || digits(fraction, 10)),
    | None => digits(mantissa, 10),
  };
  let exponent_ok = exponent.is_none_or(|e| digits(e.strip_prefix(['-', '+']).unwrap_or(e), 10));
  mantissa_ok && exponent_ok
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

#[cfg(test)]
mod tests {
  use super::is_core_number;

  #[test]
  fn recognizes_yaml_1_2_core_numbers_only() {
    for number in
      ["5", "-5", "+5", "1e3", "1.2345", "5.", ".5", "-.inf", ".NaN", "0x1F", "0o17", "1E-3", "99999999999999999999"]
    {
      assert!(is_core_number(number), "{number}");
    }
    for text in ["", ".", "-", "0.5e", "1e+", "0x", "0o8", "+0x1F", ".nan5", "1.2.3", "127.0.0.1", "a1", "1_000", "e3"]
    {
      assert!(!is_core_number(text), "{text}");
    }
  }
}
