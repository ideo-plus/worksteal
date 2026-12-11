//! ITF の値（`#bigint`・`#set`・`#map`・`#tup`・直和・レコード・真偽値）の厳格なパーサ。

use std::collections::BTreeMap;

use serde_json::Value;

/// ITF の 1 値。文字列と JSON 配列は `mbt::actionTaken` 以外に現れないので値として持たない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItfValue {
  /// `{"#bigint": "<10 進>"}`。`i128` に入らない値はパース失敗。
  Int(i128),
  /// JSON の真偽値。
  Bool(bool),
  /// `{"#set": [...]}`（順序は意味を持たない）。
  Set(Vec<ItfValue>),
  /// `{"#map": [[k, v], ...]}`。
  Map(Vec<(ItfValue, ItfValue)>),
  /// `{"#tup": [...]}`。
  Tuple(Vec<ItfValue>),
  /// `{"tag": "<名前>", "value": <値>}`。
  Variant(String, Box<ItfValue>),
  /// 素の JSON オブジェクト。
  Record(BTreeMap<String, ItfValue>),
}

impl ItfValue {
  /// JSON の値を ITF の値に写す。規則に合わない形はすべてエラーにする。
  pub fn parse(value: &Value) -> Result<Self, String> {
    match value {
      | Value::Bool(flag) => Ok(Self::Bool(*flag)),
      | Value::Object(map) => Self::parse_object(map),
      | other => Err(format!("unexpected ITF value: {other}")),
    }
  }

  fn parse_object(map: &serde_json::Map<String, Value>) -> Result<Self, String> {
    let keys: Vec<&str> = map.keys().map(String::as_str).collect();
    match keys.as_slice() {
      | ["#bigint"] => parse_bigint(&map["#bigint"]),
      | ["#set"] => Ok(Self::Set(parse_list(&map["#set"])?)),
      | ["#tup"] => Ok(Self::Tuple(parse_list(&map["#tup"])?)),
      | ["#map"] => parse_map(&map["#map"]),
      | ["tag", "value"] => match &map["tag"] {
        | Value::String(tag) => Ok(Self::Variant(tag.clone(), Box::new(Self::parse(&map["value"])?))),
        | other => Err(format!("variant tag is not a string: {other}")),
      },
      | _ if keys.iter().any(|key| key.starts_with('#')) => Err(format!("unknown ITF marker in {keys:?}")),
      | _ => map
        .iter()
        .map(|(key, item)| Ok((key.clone(), Self::parse(item)?)))
        .collect::<Result<_, String>>()
        .map(Self::Record),
    }
  }

  /// 整数。
  pub fn int(&self) -> Result<i128, String> {
    match self {
      | Self::Int(value) => Ok(*value),
      | other => Err(format!("expected int, got {other:?}")),
    }
  }

  /// 非負の整数。
  pub fn uint(&self) -> Result<u64, String> {
    u64::try_from(self.int()?).map_err(|error| error.to_string())
  }

  /// 真偽値。
  pub fn bool(&self) -> Result<bool, String> {
    match self {
      | Self::Bool(value) => Ok(*value),
      | other => Err(format!("expected bool, got {other:?}")),
    }
  }

  /// 集合の要素。
  pub fn set(&self) -> Result<&[Self], String> {
    match self {
      | Self::Set(items) => Ok(items),
      | other => Err(format!("expected set, got {other:?}")),
    }
  }

  /// 写像の組。
  pub fn map(&self) -> Result<&[(Self, Self)], String> {
    match self {
      | Self::Map(entries) => Ok(entries),
      | other => Err(format!("expected map, got {other:?}")),
    }
  }

  /// レコードのフィールド。
  pub fn field(&self, name: &str) -> Result<&Self, String> {
    match self {
      | Self::Record(fields) => fields.get(name).ok_or_else(|| format!("missing field {name}")),
      | other => Err(format!("expected record with {name}, got {other:?}")),
    }
  }

  /// 直和のタグと値。
  pub fn variant(&self) -> Result<(&str, &Self), String> {
    match self {
      | Self::Variant(tag, value) => Ok((tag, value)),
      | other => Err(format!("expected variant, got {other:?}")),
    }
  }

  /// 値を持たない直和のタグ（値は空タプルでなければならない）。
  pub fn unit_tag(&self) -> Result<&str, String> {
    let (tag, value) = self.variant()?;
    match value {
      | Self::Tuple(items) if items.is_empty() => Ok(tag),
      | other => Err(format!("variant {tag} carries {other:?}")),
    }
  }

  /// `Option[T]`（`None` / `Some(v)`）。
  pub fn option(&self) -> Result<Option<&Self>, String> {
    match self.variant()? {
      | ("None", _) => self.unit_tag().map(|_| None),
      | ("Some", value) => Ok(Some(value)),
      | (tag, _) => Err(format!("expected Option, got tag {tag}")),
    }
  }

  /// 整数の集合を昇順で。
  pub fn uint_set(&self) -> Result<Vec<u64>, String> {
    let mut out = self.set()?.iter().map(Self::uint).collect::<Result<Vec<_>, _>>()?;
    out.sort_unstable();
    Ok(out)
  }
}

fn parse_bigint(value: &Value) -> Result<ItfValue, String> {
  match value {
    | Value::String(text) => {
      text.parse::<i128>().map(ItfValue::Int).map_err(|error| format!("#bigint {text}: {error}"))
    },
    | other => Err(format!("#bigint is not a string: {other}")),
  }
}

fn parse_list(value: &Value) -> Result<Vec<ItfValue>, String> {
  match value {
    | Value::Array(items) => items.iter().map(ItfValue::parse).collect(),
    | other => Err(format!("expected a JSON array inside an ITF marker, got {other}")),
  }
}

fn parse_map(value: &Value) -> Result<ItfValue, String> {
  let Value::Array(entries) = value else { return Err(format!("#map is not an array: {value}")) };
  entries
    .iter()
    .map(|entry| match entry {
      | Value::Array(pair) if pair.len() == 2 => Ok((ItfValue::parse(&pair[0])?, ItfValue::parse(&pair[1])?)),
      | other => Err(format!("#map entry is not a pair: {other}")),
    })
    .collect::<Result<_, _>>()
    .map(ItfValue::Map)
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::ItfValue;

  #[test]
  fn values_parse_strictly() {
    let value = ItfValue::parse(&json!({"a": {"#bigint": "-3"}, "b": {"#set": [true]}})).expect("record");
    assert_eq!(value.field("a").and_then(ItfValue::int), Ok(-3));
    assert!(ItfValue::parse(&json!({"#bigint": "1e400"})).is_err(), "out of range");
    assert!(ItfValue::parse(&json!("text")).is_err(), "strings are not values");
    assert!(ItfValue::parse(&json!([1])).is_err(), "bare arrays are not values");
    assert!(ItfValue::parse(&json!({"#unknown": 1})).is_err(), "unknown markers fail");
    assert!(ItfValue::parse(&json!({"#bigint": 3})).is_err(), "bigint must be a string");
    let none = ItfValue::parse(&json!({"tag": "None", "value": {"#tup": []}})).expect("none");
    assert_eq!(none.option().map(|o| o.is_none()), Ok(true));
  }
}
