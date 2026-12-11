//! 制御ソケットの結合試験：実デーモンのループに対する正常応答・`StaleEpoch`・`RepoNotFound`・再読込・一時停止。

use std::thread;
use std::time::Duration;

use serde_json::json;
use worksteal_domain::{DomainError, IssueNumber, PriorityTier, RestrictedAction};
use worksteal_runtime::{
  ControlClient, ControlClientError, ControlCommand, ControlErrorCode, ControlRequest, DaemonExit, HostCall, RepoId,
  TaskUlid,
};

use crate::harness::{Daemon, Delays, control, run_daemon, run_daemon_with, shutdown, tasks_in, wait_status};

fn repo() -> RepoId {
  RepoId::parse("acme/alpha").expect("repo")
}

#[test]
fn control_requests_are_answered_by_the_running_loop() {
  let daemon = Daemon::new();
  let outcome = run_daemon(&daemon, |endpoints| {
    let enqueue = ControlCommand::Enqueue {
      repo: repo(),
      issues: vec![IssueNumber::new(7).expect("issue")],
      parent_issue: None,
      priority: PriorityTier::BugFirst,
    };
    let task = control(&endpoints, "e", enqueue).outcome.expect("enqueued");
    let task = TaskUlid::parse(task["task"].as_str().expect("task")).expect("ulid");
    wait_status(&endpoints, |status| tasks_in(status, "Assigned") == 1);
    let verify = |epoch| ControlCommand::VerifyEpoch { repo: repo(), task: task.clone(), epoch };
    let current = control(&endpoints, "v1", verify(1)).outcome;
    let stale = control(&endpoints, "v2", verify(9)).outcome;
    let restricted = |epoch| ControlCommand::ReportStatus {
      repo: repo(),
      task: task.clone(),
      epoch,
      pr: None,
      request_action: Some(RestrictedAction::ForcePush),
    };
    let stale_restricted = control(&endpoints, "q1", restricted(9)).outcome;
    let after_stale = wait_status(&endpoints, |_| true);
    let ghost =
      ControlCommand::VerifyEpoch { repo: RepoId::parse("ghost/repo").expect("repo"), task: task.clone(), epoch: 1 };
    let unknown = control(&endpoints, "v3", ghost).outcome;
    let paused = control(&endpoints, "p", ControlCommand::Pause { repo: Some(repo()) }).outcome;
    let resumed = control(&endpoints, "r", ControlCommand::Resume { repo: None }).outcome;
    let reloaded = control(&endpoints, "rl", ControlCommand::Reload).outcome;
    let excluded = control(&endpoints, "x", ControlCommand::Exclude { repo: repo(), task: task.clone() }).outcome;
    let escalated = control(&endpoints, "q2", restricted(1)).outcome;
    shutdown(&endpoints);
    (current, stale, unknown, paused, resumed, reloaded, excluded, (stale_restricted, after_stale, escalated))
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  assert!(outcome.stopped_in_time, "every listener stopped within the shutdown plan");
  let (current, stale, unknown, paused, resumed, reloaded, excluded, restricted) = outcome.client;
  let (stale_restricted, after_stale, escalated) = restricted;
  assert_eq!(stale_restricted, Err(ControlErrorCode::Domain(DomainError::StaleEpoch)), "the epoch is fenced first");
  assert_eq!(tasks_in(&after_stale, "Escalated"), 0, "a stale worker cannot escalate the task");
  assert_eq!(escalated.as_ref().map(|r| r["state"].clone()), Ok(json!("Escalated")), "{escalated:?}");
  assert_eq!(current, Ok(json!({"verified": true})));
  assert_eq!(stale, Err(ControlErrorCode::Domain(DomainError::StaleEpoch)));
  assert_eq!(stale.err().map(ControlErrorCode::exit_code), Some(1));
  assert_eq!(unknown, Err(ControlErrorCode::Domain(DomainError::RepoNotFound)));
  assert_eq!(paused, Ok(json!({"scope": "acme/alpha"})));
  assert_eq!(resumed, Ok(json!({"scope": "global"})));
  assert_eq!(reloaded.as_ref().map(|r| r["config_hash"].as_str().map(str::len)), Ok(Some(64)));
  assert_eq!(excluded.as_ref().map(|r| r["state"].clone()), Ok(json!("Assigned")), "{excluded:?}");
  assert!(outcome.log.contains("\"event\":\"control_rejected\""), "rejections are logged");
  assert!(outcome.log.contains("\"event\":\"maintenance_done\""), "the first tick runs retention maintenance");
  let calls = outcome.ports.host.calls();
  let ticks = calls.iter().filter(|call| matches!(call, HostCall::Budget)).count();
  let probes = calls.iter().filter(|call| matches!(call, HostCall::Activities(_))).count();
  let cut_by_shutdown = ticks.saturating_sub(probes);
  assert!(ticks >= 1 && probes <= ticks && cut_by_shutdown <= 1, "REV31-006: one batched probe per tick ({calls:?})");
  assert!(!calls.iter().any(|call| matches!(call, HostCall::Activity(_))), "no per-worktree lsof runs");
}

fn enqueue_seven() -> ControlCommand {
  ControlCommand::Enqueue {
    repo: repo(),
    issues: vec![IssueNumber::new(7).expect("issue")],
    parent_issue: None,
    priority: PriorityTier::Normal,
  }
}

/// REV46-003：ループが詰まっている間に応答の期限（10 秒）を過ぎた制御要求は `Timeout` で返り、ループが動き出した
/// 後も核へは通らない（`Timeout` なら未適用）。
#[test]
fn a_control_request_answered_with_timeout_is_never_applied() {
  let daemon = Daemon::new();
  let delays = Delays { host_first: Duration::from_secs(11), ..Delays::default() };
  let outcome = run_daemon_with(&daemon, delays, |endpoints| {
    thread::sleep(Duration::from_millis(200));
    let request = ControlRequest { id: "late".into(), command: enqueue_seven() };
    let answer = ControlClient::new(endpoints.socket.clone()).send(&request);
    let status = wait_status(&endpoints, |_| true);
    shutdown(&endpoints);
    (answer, status)
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  let (answer, status) = outcome.client;
  let timed_out = match &answer {
    | Ok(response) => response.outcome == Err(ControlErrorCode::Timeout),
    | Err(error) => *error == ControlClientError::Timeout,
  };
  assert!(timed_out, "{answer:?}");
  let total: u64 = status["pools"][0]["tasks"].as_object().expect("tasks").values().filter_map(|v| v.as_u64()).sum();
  assert_eq!(total, 0, "the timed-out enqueue was discarded: {status}");
}

/// REV46-013：`reload` の応答は新しい `config_hash` と、ホット再読込で変わったフィールドのパス（値は含めない）。
#[test]
fn a_reload_answers_the_changed_field_paths_without_values() {
  let daemon = Daemon::new();
  let path = daemon.config_path();
  let outcome = run_daemon(&daemon, move |endpoints| {
    let yaml = std::fs::read_to_string(&path).expect("yaml").replace("max_workers: 1", "max_workers: 2");
    std::fs::write(&path, yaml).expect("rewrite");
    let reloaded = control(&endpoints, "rl", ControlCommand::Reload).outcome;
    shutdown(&endpoints);
    reloaded
  });
  let reloaded = outcome.client.expect("reloaded");
  assert_eq!(reloaded["changed"], json!(["repositories[0].max_workers"]), "{reloaded}");
  assert_eq!(reloaded["config_hash"].as_str().map(str::len), Some(64));
}

/// RR46-001：核が確定した制御要求の応答は、同じ確定で期限を迎えた配送（遅い外部コマンド）を待たずに返る。
/// クライアントの応答待ち（2 秒）より配送（4 秒）が遅くても `Timeout` にならず、応答は適用済みの状態と一致する。
#[test]
fn rr46_001_a_slow_delivery_after_the_commit_never_delays_the_control_reply() {
  let daemon = Daemon::new();
  let delays = Delays { delivery: Duration::from_secs(4), ..Delays::default() };
  let outcome = run_daemon_with(&daemon, delays, |endpoints| {
    let task = control(&endpoints, "e", enqueue_seven()).outcome.expect("enqueued");
    let task = TaskUlid::parse(task["task"].as_str().expect("task")).expect("ulid");
    wait_status(&endpoints, |status| tasks_in(status, "Assigned") == 1);
    endpoints.slowdown.arm();
    let command = ControlCommand::ReportStatus {
      repo: repo(),
      task,
      epoch: 1,
      pr: None,
      request_action: Some(RestrictedAction::ForcePush),
    };
    let request = ControlRequest { id: "slow".into(), command };
    let answer = ControlClient::new(endpoints.socket.clone()).with_reply_within(Duration::from_secs(2)).send(&request);
    let status = wait_status(&endpoints, |_| true);
    shutdown(&endpoints);
    (answer, status, endpoints.slowdown.calls())
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  let (answer, status, slow_calls) = outcome.client;
  let answer = answer.expect("answered before the slow delivery finished");
  assert_eq!(answer.outcome, Ok(json!({"state": "Escalated"})), "{answer:?}");
  assert_eq!(tasks_in(&status, "Escalated"), 1, "the reply matches the applied state: {status}");
  assert!(slow_calls >= 1, "the request's own delivery went through the slow port");
}
