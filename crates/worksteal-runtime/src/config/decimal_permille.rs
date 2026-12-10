//! 小数リテラルの元の字句を浮動小数点を経由せずに千分率へ変換する。

use super::ConfigErrorCode;
use super::scalar_lexeme::is_core_number;
use super::yaml_node::YamlScalar;

/// 千分率へ変換できる小数の最大桁数（小数第 3 位）。
const MAX_FRACTION_DIGITS: usize = 3;

/// 引用なし数値字句を千分率（`round(x * 1000)` と一致する整数）へ変換する。
///
/// 小数第 4 位以降の桁（末尾ゼロを含む）・指数表記・`0x`/`0o` 表記は `InvalidFormat`、
/// `.nan`・`.inf`・負数・巨大値は `OutOfRange`、YAML 1.2 コアスキーマの数値でない字句や引用付きスカラーは
/// `TypeMismatch` を返す。範囲 `50..=800` の判定は呼び出し側が行う。
pub(crate) fn decimal_to_permille(scalar: &YamlScalar) -> Result<u64, ConfigErrorCode> {
  let text = scalar.text.as_str();
  if !scalar.plain || !is_core_number(text) {
    return Err(ConfigErrorCode::TypeMismatch);
  }
  if is_special_float(text) {
    return Err(ConfigErrorCode::OutOfRange);
  }
  if text.starts_with("0x") || text.starts_with("0o") {
    return Err(ConfigErrorCode::InvalidFormat);
  }
  let (negative, body) = match text.as_bytes().first() {
    | Some(b'-') => (true, &text[1..]),
    | Some(b'+') => (false, &text[1..]),
    | _ => (false, text),
  };
  let (whole, fraction) = split_decimal(body)?;
  let permille = scaled(whole, fraction).ok_or(ConfigErrorCode::OutOfRange)?;
  if negative && permille != 0 {
    return Err(ConfigErrorCode::OutOfRange);
  }
  Ok(permille)
}

/// `whole.fraction` に分ける。数字以外は `TypeMismatch`、指数表記と小数第 4 位以下は `InvalidFormat`。
fn split_decimal(body: &str) -> Result<(&str, &str), ConfigErrorCode> {
  let (mantissa, has_exponent) = match body.find(['e', 'E']) {
    | Some(pos) => (&body[..pos], true),
    | None => (body, false),
  };
  let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
  let all_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
  if (whole.is_empty() && fraction.is_empty()) || !all_digits(whole) || !all_digits(fraction) {
    return Err(ConfigErrorCode::TypeMismatch);
  }
  if has_exponent || fraction.len() > MAX_FRACTION_DIGITS {
    return Err(ConfigErrorCode::InvalidFormat);
  }
  Ok((whole, fraction))
}

fn is_special_float(text: &str) -> bool {
  let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
  matches!(unsigned, ".inf" | ".Inf" | ".INF") || matches!(text, ".nan" | ".NaN" | ".NAN")
}

fn scaled(whole: &str, fraction: &str) -> Option<u64> {
  let mut value: u64 = 0;
  for b in whole.bytes() {
    value = value.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
  }
  let mut digits = fraction.bytes();
  for _ in 0..MAX_FRACTION_DIGITS {
    let digit = digits.next().map_or(0, |b| u64::from(b - b'0'));
    value = value.checked_mul(10)?.checked_add(digit)?;
  }
  Some(value)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn plain(text: &str) -> YamlScalar {
    YamlScalar { text: text.to_string(), plain: true }
  }

  #[test]
  fn converts_lexemes_without_floating_point() {
    assert_eq!(decimal_to_permille(&plain("0.50")), Ok(500));
    assert_eq!(decimal_to_permille(&plain("0.05")), Ok(50));
    assert_eq!(decimal_to_permille(&plain(".8")), Ok(800));
    assert_eq!(decimal_to_permille(&plain("1.2")), Ok(1200));
    assert_eq!(decimal_to_permille(&plain("0.123")), Ok(123));
    assert_eq!(decimal_to_permille(&plain("-0.0")), Ok(0));
  }

  #[test]
  fn rejects_special_precision_and_non_numeric_lexemes() {
    assert_eq!(decimal_to_permille(&plain(".nan")), Err(ConfigErrorCode::OutOfRange));
    assert_eq!(decimal_to_permille(&plain("-.inf")), Err(ConfigErrorCode::OutOfRange));
    assert_eq!(decimal_to_permille(&plain("-0.5")), Err(ConfigErrorCode::OutOfRange));
    assert_eq!(decimal_to_permille(&plain("0.5001")), Err(ConfigErrorCode::InvalidFormat));
    assert_eq!(decimal_to_permille(&plain("5e-1")), Err(ConfigErrorCode::InvalidFormat));
    assert_eq!(decimal_to_permille(&plain("half")), Err(ConfigErrorCode::TypeMismatch));
    assert_eq!(decimal_to_permille(&plain("0.5e")), Err(ConfigErrorCode::TypeMismatch));
    assert_eq!(decimal_to_permille(&plain("0.5000")), Err(ConfigErrorCode::InvalidFormat));
    assert_eq!(decimal_to_permille(&plain("0x1F")), Err(ConfigErrorCode::InvalidFormat));
    assert_eq!(decimal_to_permille(&plain(".")), Err(ConfigErrorCode::TypeMismatch));
    let quoted = YamlScalar { text: "0.5".to_string(), plain: false };
    assert_eq!(decimal_to_permille(&quoted), Err(ConfigErrorCode::TypeMismatch));
  }
}
