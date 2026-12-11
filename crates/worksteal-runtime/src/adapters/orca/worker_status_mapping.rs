//! `worker-show --full` の `result` を `OrcaStatusSample` へ写す（3de §3.2 の 6 段の優先表）。

use serde_json::Value;
use worksteal_domain::OrcaWorkerStatus;

use crate::OrcaStatusSample;

const IDLE_ACTIVITIES: [&str; 4] = ["done", "idle", "waiting", "blocked"];

/// `worker-show --json --full` の `result` を写す。読むのは `projection.stage.activity`・`projection.stage.worker`・
/// `projection.outcome`・`projection.liveness.verdict`・`observation.agentWait` だけで、自由文や
/// `backgroundWait.commands[]` の本文は読まない。上から順に評価する。
///
/// 1. `stage.worker == "failed"`、または `liveness.verdict == "exited"` かつ `outcome != "succeeded"` → `Errored`
/// 2. `outcome == "succeeded"` または `stage.worker == "succeeded"` → `Completed`
/// 3. `liveness.verdict == "live"` かつ `stage.activity == "working"` → `Working`（`backgroundWait` の有無は問わない）
/// 4. `liveness.verdict == "live"` かつ（`stage.activity` が `done`・`idle`・`waiting`・`blocked`、または `agentWait` が非 null）→ `Idle`
/// 5. それ以外 → `Unknown`
///
/// 429・クォータは誤検出ゼロで検出する手段がないので、v1 は `QuotaPaused` を作らない（未決 N3）。
pub fn map_worker_show(result: &Value) -> OrcaStatusSample {
  let text = |pointer: &str| result.pointer(pointer).and_then(Value::as_str);
  let worker = text("/projection/stage/worker");
  let activity = text("/projection/stage/activity");
  let outcome = text("/projection/outcome");
  let verdict = text("/projection/liveness/verdict");
  let agent_wait = result.pointer("/observation/agentWait").is_some_and(|wait| !wait.is_null());
  let live = verdict == Some("live");
  let status = if worker == Some("failed") || (verdict == Some("exited") && outcome != Some("succeeded")) {
    Some(OrcaWorkerStatus::Errored)
  } else if outcome == Some("succeeded") || worker == Some("succeeded") {
    Some(OrcaWorkerStatus::Completed)
  } else if live && activity == Some("working") {
    Some(OrcaWorkerStatus::Working)
  } else if live && (activity.is_some_and(|a| IDLE_ACTIVITIES.contains(&a)) || agent_wait) {
    Some(OrcaWorkerStatus::Idle)
  } else {
    None
  };
  status.map_or(OrcaStatusSample::Unknown, OrcaStatusSample::Known)
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;
  use serde_json::{Value, json};
  use worksteal_domain::OrcaWorkerStatus;

  use super::map_worker_show;
  use crate::OrcaStatusSample;

  fn show(worker: &str, activity: &str, outcome: &str, verdict: &str) -> Value {
    json!({"projection": {
      "stage": {"worker": worker, "activity": activity, "dispatch": "dispatched"},
      "outcome": outcome,
      "liveness": {"verdict": verdict},
    }, "observation": {"status": "live"}})
  }

  fn known(status: OrcaWorkerStatus) -> OrcaStatusSample {
    OrcaStatusSample::Known(status)
  }

  #[test]
  fn background_wait_keeps_the_worker_working() {
    let mut value = show("ready", "working", "in_progress", "live");
    value["projection"]["stage"]["backgroundWait"] = json!({"since": 1, "commands": ["secret-looking text"]});
    assert_eq!(map_worker_show(&value), known(OrcaWorkerStatus::Working));
  }

  #[test]
  fn agent_wait_or_idle_activities_mean_idle() {
    for activity in ["done", "idle", "waiting", "blocked"] {
      assert_eq!(map_worker_show(&show("ready", activity, "in_progress", "live")), known(OrcaWorkerStatus::Idle));
    }
    let mut waiting = show("ready", "thinking", "in_progress", "live");
    waiting["observation"]["agentWait"] = json!({"since": 1});
    assert_eq!(map_worker_show(&waiting), known(OrcaWorkerStatus::Idle));
    waiting["observation"]["agentWait"] = Value::Null;
    assert_eq!(map_worker_show(&waiting), OrcaStatusSample::Unknown);
  }

  #[test]
  fn failure_and_exit_take_precedence() {
    assert_eq!(map_worker_show(&show("failed", "working", "succeeded", "live")), known(OrcaWorkerStatus::Errored));
    assert_eq!(map_worker_show(&show("ready", "working", "in_progress", "exited")), known(OrcaWorkerStatus::Errored));
    assert_eq!(map_worker_show(&show("ready", "done", "succeeded", "exited")), known(OrcaWorkerStatus::Completed));
    assert_eq!(
      map_worker_show(&show("succeeded", "done", "in_progress", "unknown")),
      known(OrcaWorkerStatus::Completed)
    );
  }

  #[test]
  fn unknown_vocabulary_is_unknown() {
    assert_eq!(map_worker_show(&show("ready", "working", "in_progress", "unverifiable")), OrcaStatusSample::Unknown);
    assert_eq!(map_worker_show(&show("ready", "brand-new", "in_progress", "live")), OrcaStatusSample::Unknown);
    assert_eq!(map_worker_show(&json!({})), OrcaStatusSample::Unknown);
    assert_eq!(map_worker_show(&json!(null)), OrcaStatusSample::Unknown);
  }

  fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
      Just(Value::Null),
      any::<bool>().prop_map(Value::Bool),
      prop::sample::select(vec!["failed", "succeeded", "exited", "live", "working", "done", "idle", "x"])
        .prop_map(|s| Value::String(s.to_string())),
    ];
    leaf.prop_recursive(4, 32, 6, |inner| {
      prop::collection::btree_map(
        prop::sample::select(vec![
          "projection",
          "stage",
          "worker",
          "activity",
          "outcome",
          "liveness",
          "verdict",
          "observation",
          "agentWait",
        ])
        .prop_map(str::to_string),
        inner,
        0..5,
      )
      .prop_map(|map| Value::Object(map.into_iter().collect()))
    })
  }

  proptest! {
    #[test]
    fn never_panics_and_never_reports_quota(value in arbitrary_json()) {
      prop_assert_ne!(map_worker_show(&value), known(OrcaWorkerStatus::QuotaPaused));
    }
  }
}
