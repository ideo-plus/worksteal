//! 偽 Orca の履歴と実 SQLite（再オープン含む）から独立に実測値を採取し、ITF の期待値と照合する。

use std::collections::{BTreeMap, BTreeSet};

use crate::expected_state::{ShellExpectedState, ShellKnowledge, ShellPhase};

/// 偽 Orca と実 SQLite から独立に採取した実測値。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellObservation {
  /// 偽 Orca の旧 Run 照合（`OrcaCliAdapter::reconcile_worker`＋`OrcaPort`）から実際に得た判定。
  pub observed_old_run_knowledge: ShellKnowledge,
  /// 停止要求（`requestStop`）を実際に受信・伝達したか。
  pub stop_requested: bool,
  /// 実 SQLite 上の未確定 `SpawnWorker` outbox 行の論理配送キー（`failed_retry` / `in_flight` 等）。
  pub unconfirmed_delivery_key: Option<u64>,
  /// 実 SQLite 上の未確定 `SpawnWorker` outbox 行が再試行可能（`in_flight` / `failed_retry`、非 `dead_letter`）か。
  pub unconfirmed_retryable: bool,
  /// 不可視印の保留照合（`reconcilePendingCommit(false)`）前後で消費した SQLite `attempts` 増分（`REQ-WS-033`：0 必須）。
  pub unconfirmed_attempt_delta_on_hold: u64,
  /// `task-list` 中の停止（`abortBeforeWorkerStart`）前後で消費した SQLite `attempts` 増分（`REQ-WS-033`：0 必須）。
  pub attempt_delta_on_pre_start_stop: u64,
  /// 世代別の外部起動要求回数（偽 Orca 履歴から取得）。
  pub requests_by_gen: BTreeMap<u64, u64>,
  /// 世代別の外部実起動回数（偽 Orca 履歴から取得）。
  pub actual_starts_by_gen: BTreeMap<u64, u64>,
  /// 未登録マーカーを含む余剰の偽 Orca 起動要求件数（0 でなければ即失敗）。
  pub unregistered_orca_requests: u64,
  /// 実 SQLite に確定済みの世代（`worker_dispatches` かつ `outbox_entries.status='delivered'`）。
  pub db_committed_gen: Option<u64>,
  /// 実 SQLite の `dispatch_id` を偽 Orca 発行 ID と独立照合して得た論理世代。
  pub db_committed_dispatch: Option<u64>,
  /// 実 SQLite の `outbox_entries.idempotency_key` を照合して得た論理配送キー。
  pub db_committed_key: Option<u64>,
  /// 成否不明のまま停止した際に SQLite へ永続保持された未確定配送キー（`REQ-WS-033`）。
  pub persisted_unconfirmed_key: Option<u64>,
  /// 実 SQLite に確定済みの世代集合（昇順）。
  pub committed_gens: Vec<u64>,
  /// 停止／再起動後に SQLite を再オープンして読み出した世代。
  pub reopened_db_gen: Option<u64>,
  /// 停止／再起動後に SQLite を再オープンして偽 Orca 発行 ID と独立照合した論理世代。
  pub reopened_db_dispatch: Option<u64>,
  /// 停止／再起動後に SQLite を再オープンして `outbox_entries.idempotency_key` から照合した論理配送キー。
  pub reopened_db_key: Option<u64>,
  /// 実 RuntimeCore が拒否した遅れた旧世代報告の累計件数（再起動をまたぐ累計）。
  pub late_old_rejected_count: u64,
  /// DB 確定前再起動後の再配送回数（偽 Orca の `start-requests` 履歴から独立集計）。
  pub redelivery_before_commit_count: u64,
  /// DB 確定後再起動後の再要求回数（偽 Orca の `start-requests` 履歴から独立集計）。
  pub redelivery_after_commit_count: u64,
  /// 必須の実測観測が取得できたか（欠落検出用）。
  pub sqlite_readable: bool,
  /// SQLite 観測で未対応 epoch・未登録キー・dispatch ID 不一致等を検出した場合のエラー詳細。
  pub sqlite_error: Option<String>,
  /// モック Orca の履歴が取得できたか（欠落検出用）。
  pub fake_orca_readable: bool,
  /// 運用者が `confirm-not-started` を実行したか（SQLite 実測）。
  pub operator_confirmed_not_started: bool,
  /// `stop_unknown` 監視が継続中か（SQLite 実測）。
  pub stop_unknown_active: bool,
  /// `stop_unknown` 通知（`StopUnconfirmed`）が担当 Orca Bot へ実配送された件数。
  pub stop_unknown_notice_count: usize,
  /// `stop_unknown` 通知（`StopUnconfirmed`）が 1 回だけ実配送されたか。
  pub stop_unknown_notified: bool,
  /// `stop_unknown` 後に `worker-stop` を再実行した回数（モック Orca `calls` ログから独立集計、0 必須）。
  pub stop_worker_calls_after_unknown: u64,
  /// `stop_unknown` 後の `worker-show` 監視回数（モック Orca `calls` ログから独立集計）。
  pub stop_show_checks: u64,
  /// `stop_unknown` 後の `worker-show` 監視で終了を確認したか（SQLite 実測）。
  pub stop_confirmed_exited: bool,
}

/// 期待値（ITF）と実測値（偽 Orca・実 SQLite）を厳格に比較する。
/// 必須観測の欠落・未対応行エラー・余剰起動要求・1 項目以上の差があれば `Err` を返す。
pub fn compare_expected_observed(
  step_label: &str,
  expected: &ShellExpectedState,
  observed: &ShellObservation,
) -> Result<(), String> {
  expected.verify_model_shape().map_err(|e| format!("{step_label}: {e}"))?;
  check_observation_health(step_label, observed)?;
  let mut diffs = Vec::new();
  check_eq("old_run_knowledge", &expected.old_run_knowledge, &observed.observed_old_run_knowledge, &mut diffs);
  check_eq("stop_requested", &expected.stop_requested, &observed.stop_requested, &mut diffs);
  check_map("requests_by_gen", &expected.requests_by_gen, &observed.requests_by_gen, &mut diffs);
  check_map("actual_starts_by_gen", &expected.actual_starts_by_gen, &observed.actual_starts_by_gen, &mut diffs);
  check_commit_fields(expected, observed, &mut diffs);
  check_held_unconfirmed(expected, observed, &mut diffs);
  check_counters(expected, observed, &mut diffs);
  if diffs.is_empty() {
    Ok(())
  } else {
    Err(format!("{step_label}: expected vs observed mismatch:\n  {}", diffs.join("\n  ")))
  }
}

fn check_observation_health(step_label: &str, observed: &ShellObservation) -> Result<(), String> {
  if !observed.fake_orca_readable {
    return Err(format!("{step_label}: missing required fake Orca observation"));
  }
  if observed.unregistered_orca_requests > 0 {
    return Err(format!(
      "{step_label}: unexpected unregistered worker-start requests observed: {}",
      observed.unregistered_orca_requests
    ));
  }
  if !observed.sqlite_readable {
    return Err(format!("{step_label}: missing required SQLite observation"));
  }
  if let Some(err) = &observed.sqlite_error {
    return Err(format!("{step_label}: SQLite observation integrity error: {err}"));
  }
  Ok(())
}

fn check_commit_fields(expected: &ShellExpectedState, observed: &ShellObservation, diffs: &mut Vec<String>) {
  check_eq("db_committed_gen", &expected.db_committed_gen, &observed.db_committed_gen, diffs);
  check_eq("db_committed_dispatch", &expected.db_committed_dispatch, &observed.db_committed_dispatch, diffs);
  check_eq("db_committed_key", &expected.db_committed_key, &observed.db_committed_key, diffs);
  check_eq(
    "persisted_unconfirmed_key",
    &expected.persisted_unconfirmed_key,
    &observed.persisted_unconfirmed_key,
    diffs,
  );
  check_eq("committed_gens", &expected.committed_gens, &observed.committed_gens, diffs);
  check_eq("reopened_db_gen", &expected.reopened_db_gen, &observed.reopened_db_gen, diffs);
  check_eq("reopened_db_dispatch", &expected.reopened_db_dispatch, &observed.reopened_db_dispatch, diffs);
  check_eq("reopened_db_key", &expected.reopened_db_key, &observed.reopened_db_key, diffs);
}

fn check_held_unconfirmed(expected: &ShellExpectedState, observed: &ShellObservation, diffs: &mut Vec<String>) {
  if expected.phase == ShellPhase::Held
    && expected.db_committed_gen.is_none()
    && !expected.operator_confirmed_not_started
  {
    check_eq(
      "sqlite_unconfirmed_delivery_key",
      &Some(expected.pending_delivery_key),
      &observed.unconfirmed_delivery_key,
      diffs,
    );
    check_eq("sqlite_unconfirmed_retryable", &true, &observed.unconfirmed_retryable, diffs);
    check_eq("sqlite_unconfirmed_attempt_delta_on_hold", &0_u64, &observed.unconfirmed_attempt_delta_on_hold, diffs);
  }
  if expected.phase == ShellPhase::Stopped && expected.stop_during_task_list && expected.db_committed_gen.is_none() {
    check_eq("sqlite_attempt_delta_on_pre_start_stop", &0_u64, &observed.attempt_delta_on_pre_start_stop, diffs);
  }
}

fn check_counters(expected: &ShellExpectedState, observed: &ShellObservation, diffs: &mut Vec<String>) {
  check_eq("late_old_rejected_count", &expected.late_old_rejected_count, &observed.late_old_rejected_count, diffs);
  check_eq(
    "operator_confirmed_not_started",
    &expected.operator_confirmed_not_started,
    &observed.operator_confirmed_not_started,
    diffs,
  );
  check_eq("stop_unknown_active", &expected.stop_unknown_active, &observed.stop_unknown_active, diffs);
  check_eq("stop_unknown_notified", &expected.stop_unknown_notified, &observed.stop_unknown_notified, diffs);
  check_eq(
    "stop_unknown_notice_count",
    &usize::from(expected.stop_unknown_notified),
    &observed.stop_unknown_notice_count,
    diffs,
  );
  check_eq(
    "stop_worker_calls_after_unknown",
    &expected.stop_worker_calls_after_unknown,
    &observed.stop_worker_calls_after_unknown,
    diffs,
  );
  check_eq("stop_show_checks", &expected.stop_show_checks, &observed.stop_show_checks, diffs);
  check_eq("stop_confirmed_exited", &expected.stop_confirmed_exited, &observed.stop_confirmed_exited, diffs);
  check_eq(
    "redelivery_before_commit_count",
    &expected.redelivery_before_commit_count,
    &observed.redelivery_before_commit_count,
    diffs,
  );
  check_eq(
    "redelivery_after_commit_count",
    &expected.redelivery_after_commit_count,
    &observed.redelivery_after_commit_count,
    diffs,
  );
}

fn check_eq<T: PartialEq + std::fmt::Debug>(name: &str, expected: &T, observed: &T, diffs: &mut Vec<String>) {
  if expected != observed {
    diffs.push(format!("{name}: expected {expected:?}, observed {observed:?}"));
  }
}

/// 期待値マップと実測値マップを双方向（キー集合の和集合）で比較し、余剰世代キーも確実に検出する。
fn check_map(name: &str, expected: &BTreeMap<u64, u64>, observed: &BTreeMap<u64, u64>, diffs: &mut Vec<String>) {
  let keys: BTreeSet<u64> = expected.keys().chain(observed.keys()).copied().collect();
  for generation in keys {
    let exp_val = expected.get(&generation).copied();
    let obs_val = observed.get(&generation).copied();
    if exp_val != obs_val {
      diffs.push(format!("{name}[gen={generation}]: expected {exp_val:?}, observed {obs_val:?}"));
    }
  }
}
