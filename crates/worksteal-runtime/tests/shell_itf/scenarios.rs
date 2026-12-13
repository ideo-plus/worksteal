//! Shell 専用 ITF リプレイの全 8 シナリオ、5 負対照（ミュータント反例 ITF・実ランタイム停止同期点変異）、
//! および厳格失敗条件のテスト群。

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::expected_state::{ShellExpectedState, read_record_field};
use crate::fault_injection::ShellFaultMode;
use crate::itf_trace::ItfTrace;
use crate::itf_value::ItfValue;
use crate::observation::{ShellObservation, compare_expected_observed};
use crate::replay_driver::ShellItfReplayDriver;

const VARS: [&str; 29] = [
  "phase",
  "current_gen",
  "pending_delivery_key",
  "external_fact",
  "knowledge",
  "old_run_knowledge",
  "reassign_allowed",
  "stop_requested",
  "stop_during_task_list",
  "stop_during_worker_start",
  "requests_at_stop",
  "actual_starts_at_stop",
  "external_dispatch",
  "db_committed_gen",
  "db_committed_dispatch",
  "db_committed_key",
  "reopened_db_gen",
  "reopened_db_dispatch",
  "reopened_db_key",
  "committed_gens",
  "requests_by_gen",
  "actual_starts_by_gen",
  "late_old_rejected_count",
  "restarts_before_commit",
  "restarts_after_commit",
  "redelivery_before_commit_count",
  "redelivery_count_at_last_restart",
  "last_restart_found_running",
  "redelivery_after_commit_count",
];

#[derive(Clone)]
struct StateBuilder {
  index: u64,
  action: Option<&'static str>,
  picks: Value,
  phase: &'static str,
  current_gen: u64,
  pending_delivery_key: u64,
  external_fact: &'static str,
  knowledge: &'static str,
  old_run_knowledge: &'static str,
  reassign_allowed: bool,
  stop_requested: bool,
  stop_during_task_list: bool,
  stop_during_worker_start: bool,
  requests_at_stop: u64,
  actual_starts_at_stop: u64,
  external_dispatch: Option<u64>,
  db_committed_gen: Option<u64>,
  db_committed_dispatch: Option<u64>,
  db_committed_key: Option<u64>,
  reopened_db_gen: Option<u64>,
  reopened_db_dispatch: Option<u64>,
  reopened_db_key: Option<u64>,
  committed_gens: Vec<u64>,
  req_gen1: u64,
  req_gen2: u64,
  act_gen1: u64,
  act_gen2: u64,
  late_old_rejected_count: u64,
  restarts_before_commit: u64,
  restarts_after_commit: u64,
  redelivery_before_commit_count: u64,
  redelivery_count_at_last_restart: u64,
  last_restart_found_running: bool,
  redelivery_after_commit_count: u64,
}

impl StateBuilder {
  fn init() -> Self {
    Self {
      index: 0,
      action: None,
      picks: json!({}),
      phase: "PhaseIdle",
      current_gen: 1,
      pending_delivery_key: 1,
      external_fact: "ExtNotStarted",
      knowledge: "KnowNotStarted",
      old_run_knowledge: "KnowNotStarted",
      reassign_allowed: false,
      stop_requested: false,
      stop_during_task_list: false,
      stop_during_worker_start: false,
      requests_at_stop: 0,
      actual_starts_at_stop: 0,
      external_dispatch: None,
      db_committed_gen: None,
      db_committed_dispatch: None,
      db_committed_key: None,
      reopened_db_gen: None,
      reopened_db_dispatch: None,
      reopened_db_key: None,
      committed_gens: Vec::new(),
      req_gen1: 0,
      req_gen2: 0,
      act_gen1: 0,
      act_gen2: 0,
      late_old_rejected_count: 0,
      restarts_before_commit: 0,
      restarts_after_commit: 0,
      redelivery_before_commit_count: 0,
      redelivery_count_at_last_restart: 0,
      last_restart_found_running: false,
      redelivery_after_commit_count: 0,
    }
  }

  fn next_step(&self, action: &'static str, picks: Value) -> Self {
    let mut next = self.clone();
    next.index += 1;
    next.action = Some(action);
    next.picks = picks;
    next
  }

  fn to_json(&self) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("#meta".to_string(), json!({"index": self.index}));
    if let Some(action) = self.action {
      map.insert("mbt::actionTaken".to_string(), json!(action));
      map.insert("mbt::nondetPicks".to_string(), self.picks.clone());
    }
    map.insert("phase".to_string(), unit(self.phase));
    map.insert("current_gen".to_string(), bi(self.current_gen));
    map.insert("pending_delivery_key".to_string(), bi(self.pending_delivery_key));
    map.insert("external_fact".to_string(), unit(self.external_fact));
    map.insert("knowledge".to_string(), unit(self.knowledge));
    map.insert("old_run_knowledge".to_string(), unit(self.old_run_knowledge));
    map.insert("reassign_allowed".to_string(), json!(self.reassign_allowed));
    map.insert("stop_requested".to_string(), json!(self.stop_requested));
    map.insert("stop_during_task_list".to_string(), json!(self.stop_during_task_list));
    map.insert("stop_during_worker_start".to_string(), json!(self.stop_during_worker_start));
    map.insert("requests_at_stop".to_string(), bi(self.requests_at_stop));
    map.insert("actual_starts_at_stop".to_string(), bi(self.actual_starts_at_stop));
    map.insert("external_dispatch".to_string(), opt_bi(self.external_dispatch));
    map.insert("db_committed_gen".to_string(), opt_bi(self.db_committed_gen));
    map.insert("db_committed_dispatch".to_string(), opt_bi(self.db_committed_dispatch));
    map.insert("db_committed_key".to_string(), opt_bi(self.db_committed_key));
    map.insert("reopened_db_gen".to_string(), opt_bi(self.reopened_db_gen));
    map.insert("reopened_db_dispatch".to_string(), opt_bi(self.reopened_db_dispatch));
    map.insert("reopened_db_key".to_string(), opt_bi(self.reopened_db_key));
    map.insert(
      "committed_gens".to_string(),
      json!({"#set": self.committed_gens.iter().copied().map(bi).collect::<Vec<_>>()}),
    );
    map
      .insert("requests_by_gen".to_string(), json!({"#map": [[bi(1), bi(self.req_gen1)], [bi(2), bi(self.req_gen2)]]}));
    map.insert(
      "actual_starts_by_gen".to_string(),
      json!({"#map": [[bi(1), bi(self.act_gen1)], [bi(2), bi(self.act_gen2)]]}),
    );
    map.insert("late_old_rejected_count".to_string(), bi(self.late_old_rejected_count));
    map.insert("restarts_before_commit".to_string(), bi(self.restarts_before_commit));
    map.insert("restarts_after_commit".to_string(), bi(self.restarts_after_commit));
    map.insert("redelivery_before_commit_count".to_string(), bi(self.redelivery_before_commit_count));
    map.insert("redelivery_count_at_last_restart".to_string(), bi(self.redelivery_count_at_last_restart));
    map.insert("last_restart_found_running".to_string(), json!(self.last_restart_found_running));
    map.insert("redelivery_after_commit_count".to_string(), bi(self.redelivery_after_commit_count));
    Value::Object(map)
  }
}

fn bi(n: u64) -> Value {
  json!({"#bigint": n.to_string()})
}

fn unit(tag: &str) -> Value {
  json!({"tag": tag, "value": {"#tup": []}})
}

fn opt_bi(v: Option<u64>) -> Value {
  match v {
    | Some(n) => json!({"tag": "Some", "value": bi(n)}),
    | None => unit("None"),
  }
}

fn some_pick(v: Value) -> Value {
  json!({"tag": "Some", "value": v})
}

fn build_trace(states: &[StateBuilder]) -> ItfTrace {
  let raw = json!({
    "vars": VARS,
    "states": states.iter().map(StateBuilder::to_json).collect::<Vec<_>>(),
  });
  ItfTrace::parse(&raw).expect("valid ITF trace")
}

fn scenario1a_states() -> Vec<StateBuilder> {
  let s0 = StateBuilder::init();
  let mut s1 = s0.next_step("seedUnknownOldLaunch", json!({"extFact": some_pick(unit("ExtNotStarted"))}));
  s1.phase = "PhaseHeld";
  s1.external_fact = "ExtNotStarted";
  s1.knowledge = "KnowUnknown";
  s1.old_run_knowledge = "KnowUnknown";
  s1.req_gen1 = 1;
  s1.act_gen1 = 0;

  let s2 = s1.next_step("holdUnknownStart", json!({}));
  vec![s0, s1, s2]
}

fn scenario1b_states() -> Vec<StateBuilder> {
  let s0 = StateBuilder::init();
  let mut s1 = s0.next_step("seedUnknownOldLaunch", json!({"extFact": some_pick(unit("ExtRunning"))}));
  s1.phase = "PhaseHeld";
  s1.external_fact = "ExtRunning";
  s1.knowledge = "KnowUnknown";
  s1.old_run_knowledge = "KnowUnknown";
  s1.external_dispatch = Some(1);
  s1.req_gen1 = 1;
  s1.act_gen1 = 1;

  let s2 = s1.next_step("holdUnknownStart", json!({}));

  let mut s3 = s2.next_step("reconcileOldRun", json!({}));
  s3.knowledge = "KnowAlive";
  s3.old_run_knowledge = "KnowAlive";

  vec![s0, s1, s2, s3]
}

fn scenario2_states(ext_fact: &'static str, resolved_knowledge: &'static str, old_started: bool) -> Vec<StateBuilder> {
  let s0 = StateBuilder::init();
  let mut s1 = s0.next_step("seedUnknownOldLaunch", json!({"extFact": some_pick(unit(ext_fact))}));
  s1.phase = "PhaseHeld";
  s1.external_fact = ext_fact;
  s1.knowledge = "KnowUnknown";
  s1.old_run_knowledge = "KnowUnknown";
  s1.external_dispatch = old_started.then_some(1);
  s1.req_gen1 = 1;
  s1.act_gen1 = u64::from(old_started);

  let mut s2 = s1.next_step("reconcileOldRun", json!({}));
  s2.knowledge = resolved_knowledge;
  s2.old_run_knowledge = resolved_knowledge;

  let mut s3 = s2.next_step("allowReassign", json!({}));
  s3.phase = "PhaseIdle";
  s3.current_gen = 2;
  s3.pending_delivery_key = 2;
  s3.external_fact = "ExtNotStarted";
  s3.external_dispatch = None;
  s3.reassign_allowed = true;

  let mut s4 = s3.next_step("beginTaskList", json!({"gen": some_pick(bi(2))}));
  s4.phase = "PhaseTaskListing";

  let mut s5 = s4.next_step("requestStart", json!({"gen": some_pick(bi(2))}));
  s5.phase = "PhaseWorkerStarting";
  s5.req_gen2 = 1;
  // Quint モデルと 1:1 一致：requestStart 時点では外部結果未判明のため act_gen2 == 0。

  let mut s6 = s5.next_step("resolveExternalStart", json!({"gen": some_pick(bi(2))}));
  s6.phase = "PhaseStartOutcomeKnown";
  s6.external_fact = "ExtRunning";
  s6.knowledge = "KnowStarted";
  s6.external_dispatch = Some(2);
  s6.act_gen2 = 1;

  let mut s7 = s6.next_step("commitDeliveryToDb", json!({"gen": some_pick(bi(2))}));
  s7.phase = "PhaseCommitted";
  s7.db_committed_gen = Some(2);
  s7.db_committed_dispatch = Some(2);
  s7.db_committed_key = Some(2);
  s7.committed_gens = vec![2];

  let mut s8 = s7.next_step("deliverLateOldResult", json!({"oldGen": some_pick(bi(1))}));
  s8.late_old_rejected_count = 1;

  vec![s0, s1, s2, s3, s4, s5, s6, s7, s8]
}

fn scenario3a_states() -> Vec<StateBuilder> {
  let s0 = StateBuilder::init();
  let mut s1 = s0.next_step("beginTaskList", json!({"gen": some_pick(bi(1))}));
  s1.phase = "PhaseTaskListing";

  let mut s2 = s1.next_step("requestStart", json!({"gen": some_pick(bi(1))}));
  s2.phase = "PhaseWorkerStarting";
  s2.req_gen1 = 1;

  let mut s3 = s2.next_step("restartBeforeDbCommit", json!({"extAlreadyStarted": some_pick(json!(true))}));
  s3.phase = "PhaseHeld";
  s3.external_fact = "ExtRunning";
  s3.knowledge = "KnowUnknown";
  s3.external_dispatch = Some(1);
  s3.act_gen1 = 1;
  s3.restarts_before_commit = 1;
  s3.last_restart_found_running = true;

  let mut s4 = s3.next_step("reconcilePendingCommit", json!({}));
  s4.phase = "PhaseStartOutcomeKnown";
  s4.knowledge = "KnowStarted";

  let mut s5 = s4.next_step("commitDeliveryToDb", json!({"gen": some_pick(bi(1))}));
  s5.phase = "PhaseCommitted";
  s5.db_committed_gen = Some(1);
  s5.db_committed_dispatch = Some(1);
  s5.db_committed_key = Some(1);
  s5.committed_gens = vec![1];

  let mut s6 = s5.next_step("restartAfterDbCommit", json!({}));
  s6.restarts_after_commit = 1;
  s6.last_restart_found_running = false;
  s6.reopened_db_gen = Some(1);
  s6.reopened_db_dispatch = Some(1);
  s6.reopened_db_key = Some(1);

  vec![s0, s1, s2, s3, s4, s5, s6]
}

fn scenario3b_states() -> Vec<StateBuilder> {
  let s0 = StateBuilder::init();
  let mut s1 = s0.next_step("beginTaskList", json!({"gen": some_pick(bi(1))}));
  s1.phase = "PhaseTaskListing";

  let mut s2 = s1.next_step("requestStart", json!({"gen": some_pick(bi(1))}));
  s2.phase = "PhaseWorkerStarting";
  s2.req_gen1 = 1;

  let mut s3 = s2.next_step("restartBeforeDbCommit", json!({"extAlreadyStarted": some_pick(json!(false))}));
  s3.phase = "PhaseHeld";
  s3.external_fact = "ExtNotStarted";
  s3.knowledge = "KnowUnknown";
  s3.restarts_before_commit = 1;

  let mut s4 = s3.next_step("reconcilePendingCommit", json!({}));
  s4.phase = "PhaseTaskListing";
  s4.knowledge = "KnowNotStarted";

  let mut s5 = s4.next_step("requestStart", json!({"gen": some_pick(bi(1))}));
  s5.phase = "PhaseWorkerStarting";
  s5.req_gen1 = 2;
  s5.redelivery_before_commit_count = 1;

  let mut s6 = s5.next_step("resolveExternalStart", json!({"gen": some_pick(bi(1))}));
  s6.phase = "PhaseStartOutcomeKnown";
  s6.external_fact = "ExtRunning";
  s6.knowledge = "KnowStarted";
  s6.external_dispatch = Some(1);
  s6.act_gen1 = 1;

  let mut s7 = s6.next_step("commitDeliveryToDb", json!({"gen": some_pick(bi(1))}));
  s7.phase = "PhaseCommitted";
  s7.db_committed_gen = Some(1);
  s7.db_committed_dispatch = Some(1);
  s7.db_committed_key = Some(1);
  s7.committed_gens = vec![1];

  let mut s8 = s7.next_step("restartAfterDbCommit", json!({}));
  s8.restarts_after_commit = 1;
  s8.reopened_db_gen = Some(1);
  s8.reopened_db_dispatch = Some(1);
  s8.reopened_db_key = Some(1);

  vec![s0, s1, s2, s3, s4, s5, s6, s7, s8]
}

fn scenario4_states() -> Vec<StateBuilder> {
  let s0 = StateBuilder::init();
  let mut s1 = s0.next_step("beginTaskList", json!({"gen": some_pick(bi(1))}));
  s1.phase = "PhaseTaskListing";

  let mut s2 = s1.next_step("requestStop", json!({}));
  s2.stop_requested = true;
  s2.stop_during_task_list = true;

  let mut s3 = s2.next_step("abortBeforeWorkerStart", json!({}));
  s3.phase = "PhaseStopped";

  vec![s0, s1, s2, s3]
}

fn scenario5_states() -> Vec<StateBuilder> {
  let s0 = StateBuilder::init();
  let mut s1 = s0.next_step("beginTaskList", json!({"gen": some_pick(bi(1))}));
  s1.phase = "PhaseTaskListing";

  let mut s2 = s1.next_step("requestStart", json!({"gen": some_pick(bi(1))}));
  s2.phase = "PhaseWorkerStarting";
  s2.req_gen1 = 1;

  let mut s3 = s2.next_step("requestStop", json!({}));
  s3.stop_requested = true;
  s3.stop_during_worker_start = true;
  s3.requests_at_stop = 1;

  let mut s4 = s3.next_step("resolveExternalStart", json!({"gen": some_pick(bi(1))}));
  s4.phase = "PhaseStartOutcomeKnown";
  s4.external_fact = "ExtRunning";
  s4.knowledge = "KnowStarted";
  s4.external_dispatch = Some(1);
  s4.act_gen1 = 1;

  let mut s5 = s4.next_step("commitDeliveryToDb", json!({"gen": some_pick(bi(1))}));
  s5.phase = "PhaseCommitted";
  s5.db_committed_gen = Some(1);
  s5.db_committed_dispatch = Some(1);
  s5.db_committed_key = Some(1);
  s5.committed_gens = vec![1];

  let mut s6 = s5.next_step("finishStopAfterCommit", json!({}));
  s6.phase = "PhaseStopped";

  let mut s7 = s6.next_step("reopenDbAfterStop", json!({}));
  s7.reopened_db_gen = Some(1);
  s7.reopened_db_dispatch = Some(1);
  s7.reopened_db_key = Some(1);

  vec![s0, s1, s2, s3, s4, s5, s6, s7]
}

// =============================================================================
// 正例：shell_delivery_stop_tests.qnt の全 8 シナリオ
// =============================================================================

#[test]
fn sc_035_shell_itf_scenario1a_unknown_held() {
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario1a", &build_trace(&scenario1a_states())).expect("scenario 1a replay");
  assert_eq!(steps, 2);
}

#[test]
fn sc_035_shell_itf_scenario1b_old_alive_no_new_start() {
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario1b", &build_trace(&scenario1b_states())).expect("scenario 1b replay");
  assert_eq!(steps, 3);
}

#[test]
fn sc_012_shell_itf_scenario2a_reassign_after_not_started_and_rejects_late_old_result() {
  let states = scenario2_states("ExtNotStarted", "KnowNotStarted", false);
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario2a", &build_trace(&states)).expect("scenario 2a replay");
  assert_eq!(steps, 8);
}

#[test]
fn sc_012_shell_itf_scenario2b_reassign_after_exited_and_rejects_late_old_result() {
  let states = scenario2_states("ExtExited", "KnowExited", true);
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario2b", &build_trace(&states)).expect("scenario 2b replay");
  assert_eq!(steps, 8);
}

#[test]
fn sc_014_shell_itf_scenario3a_restart_before_commit_already_started_preserves_consistency() {
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario3a", &build_trace(&scenario3a_states())).expect("scenario 3a replay");
  assert_eq!(steps, 6);
}

#[test]
fn sc_014_shell_itf_scenario3b_restart_before_commit_not_started_redelivers_once() {
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario3b", &build_trace(&scenario3b_states())).expect("scenario 3b replay");
  assert_eq!(steps, 8);
}

#[test]
fn sc_035_shell_itf_scenario4_stop_during_task_list_never_starts_worker() {
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario4", &build_trace(&scenario4_states())).expect("scenario 4 replay");
  assert_eq!(steps, 3);
}

#[test]
fn sc_035_shell_itf_scenario5_stop_during_worker_start_persists_and_reopens_db() {
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let steps = driver.replay("scenario5", &build_trace(&scenario5_states())).expect("scenario 5 replay");
  assert_eq!(steps, 7);
}

// =============================================================================
// 負対照 5 本（実ランタイム経路および Quint ミュータント反例 ITF による不一致検出）
// =============================================================================

#[test]
fn sc_035_negative_control_scenario1_mutant_unknown_as_not_started_fails() {
  // mutant_unknown_as_not_started の反例 ITF（照合前に gen=2 を要求した欠陥期待値）を無改変の実ドライバへ流す。
  let mut states = scenario1b_states();
  states[2].req_gen2 = 1;
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("neg1_mutant", &build_trace(&states)).expect_err("must detect mutant divergence");
  assert!(err.contains("requests_by_gen[gen=2]"), "{err}");
}

#[test]
fn sc_012_negative_control_scenario2_mutant_missing_gen_check_fails() {
  // mutant_missing_gen_check の反例 ITF（遅れた旧結果が gen=2 の DB 確定を gen=1 で上書き）を実ドライバへ流す。
  let mut states = scenario2_states("ExtNotStarted", "KnowNotStarted", false);
  let last = states.last_mut().expect("last step");
  last.db_committed_gen = Some(1);
  last.db_committed_dispatch = Some(1);
  last.db_committed_key = Some(1);
  last.late_old_rejected_count = 0;
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("neg2_mutant", &build_trace(&states)).expect_err("must detect stale overwrite mutant");
  assert!(err.contains("db_committed_gen"), "{err}");
}

#[test]
fn sc_014_negative_control_scenario3_mutant_redelivery_after_commit_fails() {
  // mutant_commit_restart_redelivery の反例 ITF（確定後再起動で再要求 +1）を実ドライバへ流す。
  let mut states = scenario3a_states();
  let last = states.last_mut().expect("last step");
  last.req_gen1 = 2;
  last.redelivery_after_commit_count = 1;
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("neg3_mutant", &build_trace(&states)).expect_err("must detect post-commit redelivery mutant");
  assert!(err.contains("redelivery_after_commit_count"), "{err}");
}

#[test]
fn sc_035_negative_control_scenario4_missing_stop_recheck_fails() {
  // 実 SyncDriver::drive_until で task-list 後の停止再確認を外した旧経路が worker-start へ進むことを検出する。
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::SkipStopRecheckAfterTaskList).expect("driver");
  let err = driver
    .replay("neg4_runtime", &build_trace(&scenario4_states()))
    .expect_err("must fail when worker-start runs after stop");
  assert!(err.contains("requests_by_gen[gen=1]"), "{err}");
}

#[test]
fn sc_035_negative_control_scenario5_mutant_dropped_commit_on_stop_fails() {
  // mutant_stop_drops_commit の反例 ITF（worker-start 中停止で DB 未確定のまま終了）を実ドライバへ流す。
  let mut states = scenario5_states();
  states[5].db_committed_gen = None;
  states[5].db_committed_dispatch = None;
  states[5].db_committed_key = None;
  states[5].committed_gens = Vec::new();
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("neg5_mutant", &build_trace(&states)).expect_err("must detect dropped SQLite commit mutant");
  assert!(err.contains("db_committed_dispatch"), "{err}");
}

// =============================================================================
// 厳格失敗条件（未対応アクション・必須欠落・双方向マップ余剰キー・ファイル読込）
// =============================================================================

#[test]
fn unsupported_action_fails_replay() {
  let s0 = StateBuilder::init();
  let s1 = s0.next_step("nonExistentShellAction", json!({}));
  let trace = build_trace(&[s0, s1]);
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("unknown_action", &trace).expect_err("unsupported action must fail");
  assert!(err.contains("unsupported Shell ITF action"), "{err}");
}

#[test]
fn missing_expected_itf_field_fails_replay() {
  let raw = json!({
    "vars": ["phase"],
    "states": [{"#meta": {"index": 0}, "phase": unit("PhaseIdle")}],
  });
  let trace = ItfTrace::parse(&raw).expect("minimal trace");
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("missing_field", &trace).expect_err("missing expected field must fail");
  assert!(err.contains("missing required ITF variable"), "{err}");
}

#[test]
fn missing_observation_and_extra_generation_key_fail_comparison() {
  let trace = build_trace(&scenario4_states());
  let expected = ShellExpectedState::from_itf(&trace.states[0]).expect("expected");
  let rec = ItfValue::parse(&json!({"gen": bi(1)})).expect("record");
  assert_eq!(read_record_field(&rec, "gen").and_then(ItfValue::uint), Ok(1));

  let missing_sqlite = ShellObservation {
    requests_by_gen: BTreeMap::from([(1, 0), (2, 0)]),
    actual_starts_by_gen: BTreeMap::from([(1, 0), (2, 0)]),
    db_committed_gen: None,
    db_committed_dispatch: None,
    db_committed_key: None,
    committed_gens: Vec::new(),
    reopened_db_gen: None,
    reopened_db_dispatch: None,
    reopened_db_key: None,
    late_old_rejected_count: 0,
    redelivery_before_commit_count: 0,
    redelivery_after_commit_count: 0,
    sqlite_readable: false,
    fake_orca_readable: true,
  };
  let err = compare_expected_observed("obs_missing", &expected, &missing_sqlite).expect_err("missing sqlite must fail");
  assert!(err.contains("missing required SQLite observation"), "{err}");

  let mut extra_gen = missing_sqlite;
  extra_gen.sqlite_readable = true;
  extra_gen.requests_by_gen.insert(3, 1);
  let err = compare_expected_observed("obs_extra_gen", &expected, &extra_gen).expect_err("extra gen key must fail");
  assert!(err.contains("requests_by_gen[gen=3]"), "{err}");
}

#[test]
fn itf_trace_loads_from_file_roundtrip() {
  let dir = tempfile::tempdir().expect("tempdir");
  let path = dir.path().join("scenario4.itf.json");
  let s0 = StateBuilder::init();
  let raw = json!({"vars": VARS, "states": [s0.to_json()]});
  std::fs::write(&path, serde_json::to_string(&raw).expect("json")).expect("write");
  let loaded = ItfTrace::load(&path).expect("load");
  assert_eq!(loaded.states.len(), 1);
}
