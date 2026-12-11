//! ITF の 1 状態。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::itf_value::ItfValue;

const ACTION_TAKEN: &str = "mbt::actionTaken";
const NONDET_PICKS: &str = "mbt::nondetPicks";

/// 変数を持つ状態か、`.fail()` の印（`#meta` だけ）の状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItfState {
  /// 変数の値。`quint run --mbt` の状態は実行した action 名と `nondet` の選択も持つ。
  Enabled {
    /// 変数名 → 値。
    vars: BTreeMap<String, ItfValue>,
    /// `mbt::actionTaken`。
    action: Option<String>,
    /// `mbt::nondetPicks`。
    picks: Option<ItfValue>,
  },
  /// 直前のステップが無効だった（`.fail()`）。
  Disabled,
}

impl ItfState {
  /// JSON の状態を読む。`#meta` 以外のキーは `vars` に宣言されたものだけを許す。
  pub fn parse(value: &Value, declared: &[String]) -> Result<Self, String> {
    let Value::Object(map) = value else { return Err(format!("state is not an object: {value}")) };
    if !map.contains_key("#meta") {
      return Err(format!("state without #meta: {value}"));
    }
    if map.keys().all(|key| key == "#meta") {
      return Ok(Self::Disabled);
    }
    let mut vars = BTreeMap::new();
    let mut action = None;
    let mut picks = None;
    for (key, item) in map {
      match key.as_str() {
        | "#meta" => {},
        | ACTION_TAKEN => match item {
          | Value::String(name) => action = Some(name.clone()),
          | other => return Err(format!("{ACTION_TAKEN} is not a string: {other}")),
        },
        | NONDET_PICKS => picks = Some(ItfValue::parse(item)?),
        | name if declared.iter().any(|d| d == name) => {
          vars.insert(name.to_string(), ItfValue::parse(item)?);
        },
        | name => return Err(format!("undeclared variable {name}")),
      }
    }
    Ok(Self::Enabled { vars, action, picks })
  }
}
