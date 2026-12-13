//! 偽 Orca の履歴と実 SQLite（再オープン含む）から独立に実測値を採取し、ITF の期待値と照合する。

use std::collections::{BTreeMap, BTreeSet};

use crate::expected_state::ShellExpectedState;

/// 偽 Orca と実 SQLite から独立に採取した実測値。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellObservation {
  /// 世代別の外部起動要求回数（偽 Orca 履歴から取得）。
  pub requests_by_gen: BTreeMap<u64, u64>,
  /// 世代別の外部実起動回数（偽 Orca 履歴から取得）。
  pub actual_starts_by_gen: BTreeMap<u64, u64>,
  /// 実 SQLite に確定済みの世代（`worker_dispatches` で `dispatch_id IS NOT NULL` の行）。
  pub db_committed_gen: Option<u64>,
  /// 実 SQLite に確定済みの dispatch ID に対応する論理世代（`dispatch_id IS NOT NULL`）。
  pub db_committed_dispatch: Option<u64>,
  /// 実 SQLite の `outbox_entries.idempotency_key` を照合して得た論理配送キー。
  pub db_committed_key: Option<u64>,
  /// 実 SQLite に確定済みの世代集合（昇順）。
  pub committed_gens: Vec<u64>,
  /// 停止／再起動後に SQLite を再オープンして読み出した世代。
  pub reopened_db_gen: Option<u64>,
  /// 停止／再起動後に SQLite を再オープンして読み出した dispatch ID に対応する論理世代。
  pub reopened_db_dispatch: Option<u64>,
  /// 停止／再起動後に SQLite を再オープンして `outbox_entries.idempotency_key` から照合した論理配送キー。
  pub reopened_db_key: Option<u64>,
  /// 実 RuntimeCore が拒否した遅れた旧世代報告の累計件数（`stale_epoch_rejections`）。
  pub late_old_rejected_count: u64,
  /// DB 確定前再起動後の再配送回数（偽 Orca の `start-requests` 履歴から独立集計）。
  pub redelivery_before_commit_count: u64,
  /// DB 確定後再起動後の再要求回数（偽 Orca の `start-requests` 履歴から独立集計）。
  pub redelivery_after_commit_count: u64,
  /// 必須の実測観測が取得できたか（欠落検出用）。
  pub sqlite_readable: bool,
  /// 偽 Orca の履歴が取得できたか（欠落検出用）。
  pub fake_orca_readable: bool,
}

/// 期待値（ITF）と実測値（偽 Orca・実 SQLite）を厳格に比較する。
/// 必須観測の欠落または 1 項目以上の差（余剰世代キー含む）があれば `Err` を返す。
pub fn compare_expected_observed(
  step_label: &str,
  expected: &ShellExpectedState,
  observed: &ShellObservation,
) -> Result<(), String> {
  expected.verify_model_shape().map_err(|e| format!("{step_label}: {e}"))?;
  if !observed.sqlite_readable {
    return Err(format!("{step_label}: missing required SQLite observation"));
  }
  if !observed.fake_orca_readable {
    return Err(format!("{step_label}: missing required fake Orca observation"));
  }
  let mut diffs = Vec::new();
  check_map("requests_by_gen", &expected.requests_by_gen, &observed.requests_by_gen, &mut diffs);
  check_map("actual_starts_by_gen", &expected.actual_starts_by_gen, &observed.actual_starts_by_gen, &mut diffs);
  check_eq("db_committed_gen", &expected.db_committed_gen, &observed.db_committed_gen, &mut diffs);
  check_eq("db_committed_dispatch", &expected.db_committed_dispatch, &observed.db_committed_dispatch, &mut diffs);
  check_eq("db_committed_key", &expected.db_committed_key, &observed.db_committed_key, &mut diffs);
  check_eq("committed_gens", &expected.committed_gens, &observed.committed_gens, &mut diffs);
  check_eq("reopened_db_gen", &expected.reopened_db_gen, &observed.reopened_db_gen, &mut diffs);
  check_eq("reopened_db_dispatch", &expected.reopened_db_dispatch, &observed.reopened_db_dispatch, &mut diffs);
  check_eq("reopened_db_key", &expected.reopened_db_key, &observed.reopened_db_key, &mut diffs);
  check_eq("late_old_rejected_count", &expected.late_old_rejected_count, &observed.late_old_rejected_count, &mut diffs);
  check_eq(
    "redelivery_before_commit_count",
    &expected.redelivery_before_commit_count,
    &observed.redelivery_before_commit_count,
    &mut diffs,
  );
  check_eq(
    "redelivery_after_commit_count",
    &expected.redelivery_after_commit_count,
    &observed.redelivery_after_commit_count,
    &mut diffs,
  );
  if diffs.is_empty() {
    Ok(())
  } else {
    Err(format!("{step_label}: expected vs observed mismatch:\n  {}", diffs.join("\n  ")))
  }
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
