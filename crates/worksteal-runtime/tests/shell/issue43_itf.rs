//! 独立Quint候補のITFにある状態と、SQLite・外部ポートで観測した配送結果を照合する。
use crate::support::{RepoSpec, World, config_yaml, env, healthy_budget, repo};
use serde_json::Value;
use std::path::Path;
use worksteal_domain::{OrcaWorkerStatus, Permille, TimestampSecs};
use worksteal_runtime::*;

const ALPHA: &str = "acme/alpha";

pub(super) fn states(file: &str) -> Vec<Value> {
  let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/issue43_itf/delivery").join(file);
  let itf: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
  itf["states"].as_array().unwrap().clone()
}

fn number(value: &Value) -> u64 {
  value["#bigint"].as_str().unwrap().parse().unwrap()
}
fn handle(w: &mut World, input: RuntimeInput) -> Vec<PortRequest> {
  let output = w.core.as_mut().unwrap().handle(RuntimeEnvelope { now: TimestampSecs::new(w.now), input });
  assert!(output.fatal.is_none(), "{output:?}");
  output.requests
}
fn execute(w: &mut World, req: PortRequest) -> RuntimeInput {
  let driver = SyncDriver::new(w.config_path(), env());
  driver.execute(
    &mut PortBundle {
      github: &mut w.github,
      orca: &mut w.orca,
      git: &mut w.git,
      host: &mut w.host,
      notifier: &mut w.notifier,
    },
    req,
  )
}
fn recover(w: &mut World) -> Vec<PortRequest> {
  w.core = None;
  w.core = Some(StartupOutcome::boot(&w.config_path(), &env(), healthy_budget()).unwrap());
  handle(w, RuntimeInput::Restarted)
}
fn one(requests: Vec<PortRequest>) -> PortRequest {
  let [request] = requests.try_into().expect("one request");
  request
}
fn setup() -> (World, TaskUlid, PortRequest) {
  let mut w = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  let task = w.enqueue(ALPHA, &[43]);
  let gate = one(handle(&mut w, RuntimeInput::Timer(TimerInput::ScheduleRound)));
  let verdict = execute(&mut w, gate);
  let prepare = one(handle(&mut w, verdict));
  (w, task, prepare)
}
fn counts(w: &World) -> (u64, u64) {
  let calls = w.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Start(_))).count() as u64;
  let attempts = w
    .raw()
    .query_row("SELECT attempt FROM outbox_entries WHERE effect_type='SpawnWorker'", [], |r| r.get(0))
    .map(|a: i64| u64::try_from(a).unwrap())
    .unwrap();
  (calls, attempts)
}
fn expected(d: &Value) -> (u64, u64) {
  (number(&d["sends"]), number(&d["attempts"]))
}
fn revoke(w: &mut World, task: TaskUlid, condition: &str) {
  let repo = repo(ALPHA);
  let input = match condition {
    | "Config" | "Agent" | "Model" => {
      let yaml = config_yaml(&w.db_path(), &[RepoSpec::claude(ALPHA, 1)], true);
      let yaml = match condition {
        | "Config" => yaml.replace("max_workers: 1", "max_workers: 2"),
        | "Agent" => yaml.replace("allowed_agents: [claude]", "allowed_agents: [antigravity]"),
        | _ => yaml.replace("gemini-4-neon-medium", "gemini-4-neon-low"),
      };
      w.rewrite_config(&yaml);
      let report = w.drive(RuntimeInput::Config(ConfigInput::ReloadRequested));
      assert!(matches!(report.replies.as_slice(), [ControlReply::Reloaded(..)]));
      return;
    },
    | "Permission" => RuntimeInput::Control(ControlInput::Task(TaskControl::Exclude { repo, task })),
    | "Lease" => RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo,
      worker: w.task_worker(ALPHA, &task),
      epoch: w.lease_epoch(ALPHA, &task).unwrap(),
      status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
      activity: WorktreeActivity::default(),
    }),
    | "Pause" => RuntimeInput::Control(ControlInput::Pool(PoolControl::Pause { repo })),
    | "Resource" => RuntimeInput::Heartbeat(HeartbeatInput::HostSampled(Ok(HostBudgetSample {
      kern_num_files_ratio: Permille::new(1000).unwrap(),
      active_lean_builds: 1,
      active_apalache_runs: 1,
    }))),
    | "Gate" => {
      w.orca.set_gate(repo, StartGateVerdict::Denied(GateDenial::MinGap));
      return;
    },
    | other => panic!("unknown condition {other}"),
  };
  assert!(w.drive(input).fatal.is_none());
}

#[test]
fn issue43_itf_denials_and_stale_send_mutant() {
  for file in [
    "configTest_0",
    "agentTest_5",
    "modelTest_1",
    "permissionTest_2",
    "leaseTest_3",
    "gateTest_4",
    "pauseTest_6",
    "resourceTest_7",
    "mutants/delivery_test-staleStep",
  ] {
    let trace = states(&format!("{file}.itf.json"));
    let condition = trace[2]["d"]["denied"]["#set"][0]["tag"].as_str().unwrap();
    let (mut w, task, prepare) = setup();
    assert_eq!(counts(&w), expected(&trace[1]["d"]));
    if condition == "Gate" {
      revoke(&mut w, task.clone(), condition);
    }
    let prepared = execute(&mut w, prepare);
    if condition != "Gate" {
      revoke(&mut w, task, condition);
    }
    assert!(handle(&mut w, prepared).is_empty());
    let actual = counts(&w);
    assert_eq!(actual, (0, 0), "{file}");
    assert_eq!(actual == expected(&trace[3]["d"]), !file.starts_with("mutants/"), "{file}");
  }
}

#[test]
fn config_change_then_restore_requires_a_new_final_gate_check() {
  let (mut w, task, prepare) = setup();
  let original = config_yaml(&w.db_path(), &[RepoSpec::claude(ALPHA, 1)], true);
  let prepared = execute(&mut w, prepare);
  revoke(&mut w, task, "Config");
  w.rewrite_config(&original);
  let reload = w.drive(RuntimeInput::Config(ConfigInput::ReloadRequested));
  assert!(matches!(reload.replies.as_slice(), [ControlReply::Reloaded(..)]));
  assert!(handle(&mut w, prepared).is_empty());
  assert_eq!(counts(&w), (0, 0));
  w.advance(RetrySchedule::MAX_BACKOFF_SECS);
  w.timer(TimerInput::OutboxDue);
  assert_eq!(counts(&w), (1, 1));
}

#[test]
fn issue43_itf_marker_crashes_and_lookup() {
  let trace = states("markerTest_8.itf.json");
  let (mut w, _, prepare) = setup();
  let prepared = execute(&mut w, prepare);
  // 送信可能性を記録する取引だけをロールバックする。
  let db = w.raw();
  db.execute_batch("CREATE TRIGGER reject_marker BEFORE UPDATE ON outbox_entries WHEN NEW.last_error_code='OrcaSendMayHaveStarted' BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
  let out = w.core.as_mut().unwrap().handle(RuntimeEnvelope { now: TimestampSecs::new(w.now), input: prepared });
  assert!(out.fatal.is_some() && out.requests.is_empty());
  assert_eq!(counts(&w), expected(&trace[2]["d"]));
  db.execute_batch("DROP TRIGGER reject_marker").unwrap();
  let prepare = one(recover(&mut w));
  let prepared = execute(&mut w, prepare);
  let send = one(handle(&mut w, prepared));
  assert!(matches!(send, PortRequest::StartPrepared { .. }));
  assert_eq!(counts(&w), expected(&trace[4]["d"]));
  let lookup = one(recover(&mut w));
  assert!(matches!(lookup, PortRequest::ReconcileStart { .. }));
  let absent = execute(&mut w, lookup);
  handle(&mut w, absent);
  assert_eq!(counts(&w), expected(&trace[6]["d"]));
  assert!(w.core().view().outbox().iter().any(OutboxRecord::start_unconfirmed));
}

#[test]
fn issue43_itf_recovery_and_retry_mutants() {
  for (file, early_restart) in [
    ("recoveryTest_9", false),
    ("unstartedRestartTest_10", true),
    ("mutants/delivery_test-retryStep", false),
    ("mutants/delivery_test-accountingRetryStep", false),
  ] {
    let trace = states(&format!("{file}.itf.json"));
    let (mut w, _, mut prepare) = setup();
    if early_restart {
      prepare = one(recover(&mut w));
      assert_eq!(counts(&w), expected(&trace[2]["d"]));
    }
    let prepared = execute(&mut w, prepare);
    let send = one(handle(&mut w, prepared));
    w.orca.lose_next_start_response();
    let lost = execute(&mut w, send);
    assert!(handle(&mut w, lost).is_empty(), "lost start response must not re-issue StartPrepared");
    assert_eq!(counts(&w), (1, 1));
    w.orca.set_gate(repo(ALPHA), StartGateVerdict::Denied(GateDenial::Reserved));
    let lookup = one(recover(&mut w));
    let key = match &lookup {
      | PortRequest::ReconcileStart { key, .. } => key.clone(),
      | _ => panic!("lookup"),
    };
    w.orca.fail_next_lookup(key, PortError::new(PortErrorKind::Unavailable, "not visible"));
    let unseen = execute(&mut w, lookup);
    handle(&mut w, unseen);
    let lookup = one(recover(&mut w));
    w.orca.fail_next_record(PortError::new(PortErrorKind::Unavailable, "accounting unavailable"));
    let found = execute(&mut w, lookup);
    handle(&mut w, found);
    w.advance(RetrySchedule::MAX_BACKOFF_SECS);
    let record = one(recover(&mut w));
    assert!(matches!(record, PortRequest::RecordStart { .. }));
    let recorded = execute(&mut w, record);
    handle(&mut w, recorded);
    assert_eq!(w.outbox_status("spawn:"), ["delivered"]);
    assert_eq!(counts(&w), (1, 1));
    assert_eq!(counts(&w) == expected(&trace.last().unwrap()["d"]), !file.starts_with("mutants/"));
  }
}

mod notice;
mod refetch;

#[test]
fn review43_preparation_failure_spends_no_send_attempt() {
  let trace = states("unstartedRestartTest_10.itf.json");
  for git in [true, false] {
    let (mut w, _, prepare) = setup();
    if git {
      w.git.fail_next_prepare(PortError::new(PortErrorKind::Unavailable, "git"));
    } else {
      let PortRequest::Deliver { key, .. } = &prepare else { panic!("prepare") };
      w.orca.fail_next_lookup(key.clone(), PortError::new(PortErrorKind::Unavailable, "lookup"));
    }
    let failed = execute(&mut w, prepare);
    assert!(handle(&mut w, failed).is_empty());
    assert_eq!(counts(&w), expected(&trace[2]["d"]));
    assert!(recover(&mut w).is_empty());
    w.advance(300);
    w.timer(TimerInput::OutboxDue);
    assert_eq!(counts(&w), expected(&trace[4]["d"]));
  }
}

#[test]
fn review43_permanent_preparation_failure_is_bounded_across_restarts() {
  let (mut w, _, mut prepare) = setup();
  for failure in 1..=RetrySchedule::MAX_ATTEMPTS {
    w.git.fail_next_guard(PortError::new(PortErrorKind::Unavailable, "guard"));
    let failed = execute(&mut w, prepare);
    let next = handle(&mut w, failed);
    assert_eq!(counts(&w), (0, 0));
    if failure == RetrySchedule::MAX_ATTEMPTS {
      assert_eq!(w.outbox_status("spawn:"), ["dead_letter"]);
      assert_eq!(next.len(), 1);
      break;
    }
    assert!(next.is_empty() && recover(&mut w).is_empty());
    w.advance(RetrySchedule::MAX_BACKOFF_SECS);
    prepare = one(recover(&mut w));
  }
}
