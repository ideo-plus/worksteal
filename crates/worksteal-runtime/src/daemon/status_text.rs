//! `worksteal status`（`--json` なし）の人が読む形。値は `status` の要約（数と旗）だけから作る。

use std::fmt::Write as _;

use serde_json::Value;

/// `status` の要約を行の並びにする：全体の 1 行と、リポジトリごとの 1 行。
pub fn status_text(summary: &Value) -> String {
  let mut out = String::new();
  if summary.get("database").and_then(Value::as_str) == Some("absent") {
    out.push_str("database: absent (not created yet)\n");
  }
  let _ = writeln!(
    out,
    "global_paused={} commit_seq={} outbox_open={}",
    summary.get("global_paused").unwrap_or(&Value::Null),
    summary.get("commit_seq").unwrap_or(&Value::Null),
    summary.get("outbox_open").unwrap_or(&Value::Null),
  );
  for pool in summary.get("pools").and_then(Value::as_array).into_iter().flatten() {
    let field = |name: &str| pool.get(name).cloned().unwrap_or(Value::Null);
    let repo = pool.get("repo").and_then(Value::as_str).unwrap_or("?");
    let _ = write!(
      out,
      "{repo} paused={} busy={}/{} slots={}",
      field("paused"),
      field("busy"),
      field("max_workers"),
      field("slots")
    );
    for (state, count) in pool.get("tasks").and_then(Value::as_object).into_iter().flatten() {
      let _ = write!(out, " {state}={count}");
    }
    out.push('\n');
  }
  out
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::status_text;

  #[test]
  fn renders_one_line_per_pool() {
    let summary = json!({
      "global_paused": false, "commit_seq": 3, "outbox_open": 0,
      "pools": [{"repo": "o/r", "paused": true, "max_workers": 2, "busy": 1, "slots": 2, "tasks": {"Queued": 4}}],
    });
    assert_eq!(
      status_text(&summary),
      "global_paused=false commit_seq=3 outbox_open=0\no/r paused=true busy=1/2 slots=2 Queued=4\n"
    );
    let absent = json!({"database": "absent", "global_paused": false, "commit_seq": 0, "outbox_open": 0, "pools": []});
    assert_eq!(
      status_text(&absent),
      "database: absent (not created yet)\nglobal_paused=false commit_seq=0 outbox_open=0\n"
    );
  }
}
