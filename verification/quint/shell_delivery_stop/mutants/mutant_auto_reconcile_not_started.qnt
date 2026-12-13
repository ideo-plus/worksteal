// -*- mode: Quint; -*-
// 負対照ミュータント 10（Issue #73 案 1）：自動照合（reconcileOldRun）が一覧不在（ExtNotStarted）を
// 運用者の明示確認なしに KnowNotStarted（未起動確定）へ倒してしまう欠陥。
// 破壊対象不変条件：noAutoNotStartedWithoutOperatorConfirmInv

module mutant_auto_reconcile_not_started {
  import shell_delivery_stop as S from "../shell_delivery_stop"

  action init: bool = S::init

  action buggyAutoReconcileNotStarted: bool = all {
    S::phase == S::PhaseHeld,
    S::old_run_knowledge == S::KnowUnknown,
    S::external_fact == S::ExtNotStarted,
    S::phase' = S::PhaseHeld,
    S::current_gen' = S::current_gen,
    S::pending_delivery_key' = S::pending_delivery_key,
    S::external_fact' = S::external_fact,
    S::knowledge' = S::KnowNotStarted,
    S::old_run_knowledge' = S::KnowNotStarted,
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
    S::operator_confirmed_not_started' = false,
    S::stop_unknown_active' = S::stop_unknown_active,
    S::stop_worker_calls_after_unknown' = S::stop_worker_calls_after_unknown,
    S::stop_unknown_notified' = S::stop_unknown_notified,
    S::stop_show_checks' = S::stop_show_checks,
    S::stop_confirmed_exited' = S::stop_confirmed_exited,
  }

  action step: bool = any {
    S::seedUnknownOldLaunch(S::ExtNotStarted),
    buggyAutoReconcileNotStarted,
  }

  val targetInv: bool = S::noAutoNotStartedWithoutOperatorConfirmInv

  run counterexampleTest =
    init
      .then(S::seedUnknownOldLaunch(S::ExtNotStarted))
      .then(buggyAutoReconcileNotStarted)
      .expect(not(targetInv))
}
