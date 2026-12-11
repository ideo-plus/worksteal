//! ITF のトレース全体。

use std::path::Path;

use serde_json::Value;

use crate::itf_state::ItfState;

/// 1 本のトレース（`vars` は集合として読み、重複を許す）。
#[derive(Debug, Clone)]
pub struct ItfTrace {
  /// 状態の列（先頭が `init`）。
  pub states: Vec<ItfState>,
}

impl ItfTrace {
  /// ファイルから読む。
  pub fn load(path: &Path) -> Result<Self, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let json: Value = serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    Self::parse(&json).map_err(|error| format!("{}: {error}", path.display()))
  }

  /// JSON のトレースを読む。
  pub fn parse(json: &Value) -> Result<Self, String> {
    let Some(Value::Array(raw_vars)) = json.get("vars") else { return Err("missing vars".to_string()) };
    let mut vars = Vec::new();
    for var in raw_vars {
      let Value::String(name) = var else { return Err(format!("var is not a string: {var}")) };
      if !vars.contains(name) {
        vars.push(name.clone());
      }
    }
    let Some(Value::Array(raw_states)) = json.get("states") else { return Err("missing states".to_string()) };
    let states = raw_states.iter().map(|state| ItfState::parse(state, &vars)).collect::<Result<Vec<_>, _>>()?;
    if !matches!(states.first(), Some(ItfState::Enabled { .. })) {
      return Err("the initial state is missing or disabled".to_string());
    }
    Ok(Self { states })
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::ItfTrace;
  use crate::itf_state::ItfState;

  #[test]
  fn duplicate_vars_and_disabled_states_are_read() {
    let trace = ItfTrace::parse(&json!({
      "vars": ["x", "mbt::actionTaken", "x", "mbt::actionTaken"],
      "states": [{"#meta": {"index": 0}, "x": true, "mbt::actionTaken": "init"}, {"#meta": {"index": 1}}],
    }))
    .expect("trace");
    assert_eq!(trace.states[1], ItfState::Disabled);
    assert!(ItfTrace::parse(&json!({"vars": ["x"], "states": [{"y": true}]})).is_err(), "undeclared variable");
    assert!(ItfTrace::parse(&json!({"vars": ["x"], "states": [{"#meta": {}}]})).is_err(), "disabled initial state");
    let empty = json!({"vars": ["x"], "states": [{"#meta": {"index": 0}, "x": true}, {}]});
    assert!(ItfTrace::parse(&empty).is_err(), "an empty object is not a disabled state");
  }
}
