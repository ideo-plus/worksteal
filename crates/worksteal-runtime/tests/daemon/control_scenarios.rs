//! 制御ソケットの結合試験：実デーモンのループに対する正常応答・`StaleEpoch`・`RepoNotFound`・再読込・一時停止。

use serde_json::json;
use worksteal_domain::{DomainError, IssueNumber, PriorityTier, RestrictedAction};
use worksteal_runtime::{ControlCommand, ControlErrorCode, DaemonExit, HostCall, RepoId, TaskUlid};

use crate::harness::{Daemon, control, run_daemon, shutdown, tasks_in, wait_status};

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
  assert!(ticks >= 1 && probes == ticks, "REV31-006: one batched probe per tick ({calls:?})");
  assert!(!calls.iter().any(|call| matches!(call, HostCall::Activity(_))), "no per-worktree lsof runs");
}
