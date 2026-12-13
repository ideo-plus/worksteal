//! Shell 専用 ITF リプレイ試験：
//! - 正常系 17 シナリオ：実 `quint test --out-itf` 出力（`verification/quint/shell_delivery_stop/traces/scenarios/`）を直接読み込んで再生する。
//! - 負対照 11 本：実 `quint test --match=counterexampleTest --out-itf` 反例出力（`verification/quint/shell_delivery_stop/traces/mutants/`）を無改変ドライバへ再生し不一致を検出する。
//! - 実ランタイム負対照 1 本：シナリオ 4 実 ITF に対し同一停止条件のまま停止再確認だけを除去する `SkipStopRecheckAfterTaskList` で失敗を検出する。
//! - 不正 ITF 入力ユニット試験：未対応アクション・必須欠落・重複マップキー・必須観測欠落・余剰世代キーを検証する（これらのみ最小手書き JSON を使用）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::action_map::StepTable;
use crate::expected_state::{ShellExpectedState, ShellKnowledge, read_record_field};
use crate::fault_injection::ShellFaultMode;
use crate::itf_trace::ItfTrace;
use crate::itf_value::ItfValue;
use crate::observation::{ShellObservation, compare_expected_observed};
use crate::replay_driver::ShellItfReplayDriver;

fn traces_root() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/quint/shell_delivery_stop/traces")
}

fn load_pair(subdir: &str, name: &str) -> (ItfTrace, StepTable) {
  let dir = traces_root().join(subdir);
  let trace = ItfTrace::load(&dir.join(format!("{name}.itf.json"))).expect("load ITF");
  let raw_steps = std::fs::read_to_string(dir.join(format!("{name}.steps.json"))).expect("read steps.json");
  let table: StepTable = serde_json::from_str(&raw_steps).expect("parse steps.json");
  (trace, table)
}

fn replay_scenario_ok(test_name: &str) -> usize {
  let (trace, table) = load_pair("scenarios", test_name);
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  driver.replay_with_steps(test_name, &trace, &table.steps).expect("scenario replay")
}

fn replay_mutant_must_fail(mutant_name: &str) -> String {
  let (trace, table) = load_pair("mutants", mutant_name);
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  driver
    .replay_with_steps(mutant_name, &trace, &table.steps)
    .expect_err("real Quint mutant counterexample ITF must fail replay")
}

// =============================================================================
// 正例：実 Quint 出力 ITF（verification/quint/shell_delivery_stop/traces/scenarios/）全 17 シナリオ
// =============================================================================

#[test]
fn sc_035_shell_itf_scenario1a_unknown_held() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario1UnknownHeldTest"), 2);
}

#[test]
fn sc_035_shell_itf_scenario1b_old_alive_no_new_start() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario1OldAliveNoNewStartTest"), 3);
}

#[test]
fn sc_012_shell_itf_scenario2a_reassign_after_not_started_and_rejects_late_old_result() {
  assert_eq!(replay_scenario_ok("sc012And035ShellScenario2ReassignAfterNotStartedTest"), 9);
}

#[test]
fn sc_035_shell_itf_scenario6_stop_unknown_monitors_with_worker_show_until_exited() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario6StopUnknownMonitorUntilExitedTest"), 10);
}

#[test]
fn sc_012_shell_itf_scenario2b_reassign_after_exited_and_rejects_late_old_result() {
  assert_eq!(replay_scenario_ok("sc012And035ShellScenario2ReassignAfterExitedTest"), 8);
}

#[test]
fn sc_035_shell_itf_scenario2c_reassign_after_pre_commit_restart_reconcile() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario2cReassignAfterPreCommitRestartReconcileTest"), 4);
}

#[test]
fn sc_035_shell_itf_scenario2d_same_run_restart_confirm_not_started() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario2dSameRunRestartConfirmNotStartedTest"), 10);
}

#[test]
fn sc_014_shell_itf_scenario3a_restart_before_commit_already_started_preserves_consistency() {
  assert_eq!(replay_scenario_ok("sc014And035ShellScenario3RestartBeforeCommitAlreadyStartedTest"), 6);
}

#[test]
fn sc_014_shell_itf_scenario3b_restart_before_commit_not_started_redelivers_once() {
  assert_eq!(replay_scenario_ok("sc014And035ShellScenario3RestartBeforeCommitNotStartedTest"), 5);
}

#[test]
fn sc_014_shell_itf_scenario3c_restart_after_outcome_before_db_commit() {
  assert_eq!(replay_scenario_ok("sc014And035ShellScenario3RestartAfterOutcomeBeforeDbCommitTest"), 7);
}

#[test]
fn sc_035_shell_itf_scenario4_stop_during_task_list_never_starts_worker() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario4StopDuringTaskListTest"), 3);
}

#[test]
fn sc_035_shell_itf_scenario5a_stop_during_worker_start_persists_and_reopens_db() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario5StopDuringWorkerStartPersistsTest"), 7);
}

#[test]
fn sc_035_shell_itf_scenario5c_stop_after_external_outcome_persists_and_reopens_db() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario5StopAfterExternalOutcomePersistsTest"), 7);
}

#[test]
fn sc_035_shell_itf_scenario5b_stop_preserving_unconfirmed_reconciles_same_key() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario5StopPreservingUnconfirmedAndReconcileTest"), 7);
}

#[test]
fn sc_035_shell_itf_scenario5d_invisible_marker_hold_and_restop_preserves_key() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario5dInvisibleMarkerHoldAndReStopPreservesKeyTest"), 11);
}

#[test]
fn sc_035_shell_itf_scenario5e_crash_restart_invisible_stop_preserves_key() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario5eCrashRestartInvisibleStopPreservesKeyTest"), 9);
}

#[test]
fn sc_035_shell_itf_scenario5f_seed_unknown_not_started_stop_and_reconcile() {
  assert_eq!(replay_scenario_ok("sc035ShellScenario5fSeedUnknownNotStartedStopAndReconcileTest"), 6);
}

#[test]
fn sc_014_launched_unrecorded_gate_retry_after_restart() {
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  driver.verify_launched_unrecorded_gate_retry().expect("LaunchedUnrecorded gate retry must succeed");
}

// =============================================================================
// 負対照：実 Quint ミュータント反例 ITF 11 本＋実ランタイム停止同期点変異 1 本
// =============================================================================

#[test]
fn sc_035_negative_control_mutant1_unknown_as_not_started_fails() {
  let err = replay_mutant_must_fail("mutant_unknown_as_not_started");
  assert!(err.contains("requests_by_gen[gen=2]"), "{err}");
}

#[test]
fn sc_012_negative_control_mutant2_missing_gen_check_fails() {
  let err = replay_mutant_must_fail("mutant_missing_gen_check");
  assert!(err.contains("db_committed_gen"), "{err}");
}

#[test]
fn sc_014_negative_control_mutant3_commit_restart_redelivery_fails() {
  let err = replay_mutant_must_fail("mutant_commit_restart_redelivery");
  assert!(err.contains("redelivery_after_commit_count"), "{err}");
}

#[test]
fn sc_035_negative_control_mutant4_missing_stop_recheck_itf_fails() {
  let err = replay_mutant_must_fail("mutant_missing_stop_recheck");
  assert!(err.contains("requests_by_gen[gen=1]"), "{err}");
}

#[test]
fn sc_035_negative_control_scenario4_runtime_missing_stop_recheck_fails() {
  let (trace, table) = load_pair("scenarios", "sc035ShellScenario4StopDuringTaskListTest");
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::SkipStopRecheckAfterTaskList).expect("driver");
  let err = driver
    .replay_with_steps("neg4_runtime", &trace, &table.steps)
    .expect_err("runtime without stop recheck must fail on unregistered worker-start");
  assert!(err.contains("unregistered worker-start"), "{err}");
}

#[test]
fn sc_035_negative_control_mutant5_stop_drops_commit_fails() {
  let err = replay_mutant_must_fail("mutant_stop_drops_commit");
  assert!(err.contains("db_committed_gen"), "{err}");
}

#[test]
fn sc_035_negative_control_mutant6_reassign_unreconciled_restart_fails() {
  let err = replay_mutant_must_fail("mutant_reassign_unreconciled_restart");
  assert!(err.contains("db_committed_gen"), "{err}");
}

#[test]
fn sc_014_negative_control_mutant7_double_count_start_after_outcome_restart_fails() {
  let err = replay_mutant_must_fail("mutant_double_count_start_after_outcome_restart");
  assert!(err.contains("actual_starts_by_gen[gen=1]"), "{err}");
}

#[test]
fn sc_035_negative_control_mutant8_stop_discards_unconfirmed_fails() {
  let err = replay_mutant_must_fail("mutant_stop_discards_unconfirmed");
  assert!(err.contains("persisted_unconfirmed_key"), "{err}");
}

#[test]
fn sc_035_negative_control_mutant9_stop_known_outcome_keeps_key_only_fails() {
  let err = replay_mutant_must_fail("mutant_stop_known_outcome_keeps_key_only");
  assert!(err.contains("db_committed_gen"), "{err}");
}

#[test]
fn sc_035_negative_control_mutant10_auto_reconcile_not_started_fails() {
  let err = replay_mutant_must_fail("mutant_auto_reconcile_not_started");
  assert!(err.contains("old_run_knowledge"), "{err}");
}

#[test]
fn sc_035_negative_control_mutant11_repeat_stop_after_stop_unknown_fails() {
  let err = replay_mutant_must_fail("mutant_repeat_stop_after_stop_unknown");
  assert!(err.contains("stop_worker_calls_after_unknown"), "{err}");
}

// =============================================================================
// 厳格失敗条件（不正入力ユニット試験：未対応アクション・欠落・重複キー・観測欠落・余剰キー）
// =============================================================================

#[test]
fn unsupported_action_fails_replay() {
  let (mut trace, _) = load_pair("scenarios", "sc035ShellScenario4StopDuringTaskListTest");
  if let crate::itf_state::ItfState::Enabled { action, .. } = &mut trace.states[1] {
    *action = Some("nonExistentShellAction".to_string());
  }
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("unknown_action", &trace).expect_err("unsupported action must fail");
  assert!(err.contains("unsupported Shell ITF action"), "{err}");
}

#[test]
fn missing_expected_itf_field_fails_replay() {
  let raw = json!({
    "vars": ["phase"],
    "states": [{"#meta": {"index": 0}, "phase": {"tag": "PhaseIdle", "value": {"#tup": []}}}],
  });
  let trace = ItfTrace::parse(&raw).expect("minimal trace");
  let mut driver = ShellItfReplayDriver::new(ShellFaultMode::None).expect("driver");
  let err = driver.replay("missing_field", &trace).expect_err("missing expected field must fail");
  assert!(err.contains("missing required ITF variable"), "{err}");
}

#[test]
fn duplicate_map_key_in_itf_fails_parsing() {
  let (mut trace, _) = load_pair("scenarios", "sc035ShellScenario4StopDuringTaskListTest");
  if let crate::itf_state::ItfState::Enabled { vars, .. } = &mut trace.states[0] {
    vars.insert(
      "requests_by_gen".to_string(),
      ItfValue::Map(vec![
        (ItfValue::Int(1), ItfValue::Int(1)),
        (ItfValue::Int(1), ItfValue::Int(0)),
        (ItfValue::Int(2), ItfValue::Int(0)),
      ]),
    );
  }
  let err = ShellExpectedState::from_itf(&trace.states[0]).expect_err("duplicate map key must fail");
  assert!(err.contains("duplicate map key 1"), "{err}");
}

#[test]
fn missing_observation_and_extra_generation_key_fail_comparison() {
  let (trace, _) = load_pair("scenarios", "sc035ShellScenario4StopDuringTaskListTest");
  let expected = ShellExpectedState::from_itf(&trace.states[0]).expect("expected");
  let rec = ItfValue::parse(&json!({"gen": {"#bigint": "1"}})).expect("record");
  assert_eq!(read_record_field(&rec, "gen").and_then(ItfValue::uint), Ok(1));

  let missing_sqlite = ShellObservation {
    observed_old_run_knowledge: ShellKnowledge::NotStarted,
    stop_requested: false,
    unconfirmed_delivery_key: None,
    unconfirmed_retryable: false,
    unconfirmed_attempt_delta_on_hold: 0,
    attempt_delta_on_pre_start_stop: 0,
    requests_by_gen: BTreeMap::from([(1, 0), (2, 0)]),
    actual_starts_by_gen: BTreeMap::from([(1, 0), (2, 0)]),
    unregistered_orca_requests: 0,
    db_committed_gen: None,
    db_committed_dispatch: None,
    db_committed_key: None,
    persisted_unconfirmed_key: None,
    committed_gens: Vec::new(),
    reopened_db_gen: None,
    reopened_db_dispatch: None,
    reopened_db_key: None,
    late_old_rejected_count: 0,
    redelivery_before_commit_count: 0,
    redelivery_after_commit_count: 0,
    sqlite_readable: false,
    sqlite_error: None,
    fake_orca_readable: true,
    operator_confirmed_not_started: false,
    stop_unknown_active: false,
    stop_unknown_notice_count: 0,
    stop_unknown_notified: false,
    stop_worker_calls_after_unknown: 0,
    stop_show_checks: 0,
    stop_confirmed_exited: false,
  };
  let err = compare_expected_observed("obs_missing", &expected, &missing_sqlite).expect_err("missing sqlite must fail");
  assert!(err.contains("missing required SQLite observation"), "{err}");

  let mut extra_gen = missing_sqlite;
  extra_gen.sqlite_readable = true;
  extra_gen.requests_by_gen.insert(3, 1);
  let err = compare_expected_observed("obs_extra_gen", &expected, &extra_gen).expect_err("extra gen key must fail");
  assert!(err.contains("requests_by_gen[gen=3]"), "{err}");

  let stopped_expected = ShellExpectedState::from_itf(&trace.states[3]).expect("scenario 4 stopped state");
  let mut consumed_attempt = extra_gen;
  consumed_attempt.requests_by_gen.remove(&3);
  consumed_attempt.stop_requested = true;
  consumed_attempt.attempt_delta_on_pre_start_stop = 1;
  let err = compare_expected_observed("obs_pre_start_attempt", &stopped_expected, &consumed_attempt)
    .expect_err("attempt consumption on pre-start stop must fail");
  assert!(err.contains("sqlite_attempt_delta_on_pre_start_stop"), "{err}");
}

#[test]
fn reconcile_pending_commit_requires_explicit_marker_visible_pick() {
  use crate::action_map::{ExternalFact, ShellAction, decode_action};
  use crate::itf_state::ItfState;

  let missing = ItfState::Enabled {
    vars: BTreeMap::new(),
    action: Some("reconcilePendingCommit".to_string()),
    picks: Some(ItfValue::Record(BTreeMap::new())),
  };
  let err = decode_action(&missing, 1, ExternalFact::Running, true).expect_err("missing markerVisible must fail");
  assert!(err.contains("missing required nondetPick `markerVisible`"), "{err}");

  let explicit_false = ItfState::Enabled {
    vars: BTreeMap::new(),
    action: Some("reconcilePendingCommit".to_string()),
    picks: Some(ItfValue::Record(BTreeMap::from([(
      "markerVisible".to_string(),
      ItfValue::Variant("Some".to_string(), Box::new(ItfValue::Bool(false))),
    )]))),
  };
  let decoded = decode_action(&explicit_false, 1, ExternalFact::Running, true).expect("explicit false must decode");
  assert_eq!(decoded, ShellAction::ReconcilePendingCommit(false));
}
