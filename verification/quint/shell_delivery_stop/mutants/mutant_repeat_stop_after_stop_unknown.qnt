// -*- mode: Quint; -*-
// 負対照ミュータント 11（Issue #73 契約②）：stop_unknown 発生後に worker-show 監視へ切り替えず、
// worker-stop を再実行（再停止）してしまう欠陥。
// 破壊対象不変条件：noRepeatStopAfterStopUnknownInv

module mutant_repeat_stop_after_stop_unknown {
  import shell_delivery_stop as S from "../shell_delivery_stop"

  action init: bool = S::init

  action buggyRepeatStopAfterUnknown: bool = all {
    S::phase == S::PhaseHeld,
    S::stop_unknown_active,
    S::phase' = S::PhaseHeld,
    S::current_gen' = S::current_gen,
    S::pending_delivery_key' = S::pending_delivery_key,
    S::external_fact' = S::external_fact,
    S::knowledge' = S::knowledge,
    S::old_run_knowledge' = S::old_run_knowledge,
    S::gen1_restart_unreconciled' = S::gen1_restart_unreconciled,
    S::reassign_allowed' = false,
    S::stop_requested' = S::stop_requested,
    S::stop_during_task_list' = S::stop_during_task_list,
    S::stop_during_worker_start' = S::stop_during_worker_start,
    S::requests_at_stop' = S::requests_at_stop,
    S::actual_starts_at_stop' = S::actual_starts_at_stop,
    S::external_dispatch' = S::external_dispatch,
    S::db_committed_gen' = S::db_committed_gen,
    S::db_committed_dispatch' = S::db_committed_dispatch,
    S::db_committed_key' = S::db_committed_key,
    S::persisted_unconfirmed_key' = S::persisted_unconfirmed_key,
    S::reopened_db_gen' = S::reopened_db_gen,
    S::reopened_db_dispatch' = S::reopened_db_dispatch,
    S::reopened_db_key' = S::reopened_db_key,
    S::committed_gens' = S::committed_gens,
    S::requests_by_gen' = S::requests_by_gen,
    S::actual_starts_by_gen' = S::actual_starts_by_gen,
    S::late_old_rejected_count' = S::late_old_rejected_count,
    S::restarts_before_commit' = S::restarts_before_commit,
    S::restarts_after_commit' = S::restarts_after_commit,
    S::redelivery_before_commit_count' = S::redelivery_before_commit_count,
    S::redelivery_count_at_last_restart' = S::redelivery_count_at_last_restart,
    S::last_restart_found_running' = S::last_restart_found_running,
    S::redelivery_after_commit_count' = S::redelivery_after_commit_count,
    S::old_run_seeded' = S::old_run_seeded,
    S::operator_confirmed_not_started' = S::operator_confirmed_not_started,
    S::stop_unknown_active' = true,
    S::stop_worker_calls_after_unknown' = S::stop_worker_calls_after_unknown + 1,
    S::stop_unknown_notified' = S::stop_unknown_notified,
    S::stop_show_checks' = S::stop_show_checks,
    S::stop_confirmed_exited' = S::stop_confirmed_exited,
  }

  action step: bool = any {
    S::seedUnknownOldLaunch(S::ExtRunning),
    S::reconcileOldRun,
    S::observeStopUnknown,
    buggyRepeatStopAfterUnknown,
  }

  val targetInv: bool = S::noRepeatStopAfterStopUnknownInv

  run counterexampleTest =
    init
      .then(S::seedUnknownOldLaunch(S::ExtRunning))
      .then(S::reconcileOldRun)
      .then(S::observeStopUnknown)
      .then(buggyRepeatStopAfterUnknown)
      .expect(not(targetInv))
}
