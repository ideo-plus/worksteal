// -*- mode: Quint; -*-
// 負対照ミュータント 2：世代照合が抜けており、遅れた旧世代の結果が現行世代の DB 確定を上書きする欠陥。
// 破壊対象不変条件：lateOldResultNeverOverwritesCurrentCommitInv

module mutant_missing_gen_check {
  import shell_delivery_stop as S from "../shell_delivery_stop"

  action init: bool = S::init

  action buggyAcceptLateOldResult(oldGen: S::Gen): bool = all {
    oldGen < S::current_gen,
    S::db_committed_gen == S::Some(S::current_gen),
    S::phase == S::PhaseCommitted,
    S::phase' = S::phase,
    S::current_gen' = S::current_gen,
    S::pending_delivery_key' = S::pending_delivery_key,
    S::external_fact' = S::external_fact,
    S::knowledge' = S::knowledge,
    S::old_run_knowledge' = S::old_run_knowledge,
    S::gen1_restart_unreconciled' = S::gen1_restart_unreconciled,
    S::reassign_allowed' = S::reassign_allowed,
    S::stop_requested' = S::stop_requested,
    S::stop_during_task_list' = S::stop_during_task_list,
    S::stop_during_worker_start' = S::stop_during_worker_start,
    S::requests_at_stop' = S::requests_at_stop,
    S::actual_starts_at_stop' = S::actual_starts_at_stop,
    S::external_dispatch' = S::external_dispatch,
    // 欠陥：世代照合せずに旧世代で DB 確定を上書きする
    S::db_committed_gen' = S::Some(oldGen),
    S::db_committed_dispatch' = S::Some(oldGen),
    S::db_committed_key' = S::Some(oldGen),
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
    S::stop_unknown_active' = S::stop_unknown_active,
    S::stop_worker_calls_after_unknown' = S::stop_worker_calls_after_unknown,
    S::stop_unknown_notified' = S::stop_unknown_notified,
    S::stop_show_checks' = S::stop_show_checks,
    S::stop_confirmed_exited' = S::stop_confirmed_exited,
  }

  action step: bool = any {
    S::seedUnknownOldLaunch(S::ExtNotStarted),
    S::reconcileOldRun,
    S::operatorConfirmNotStarted,
    S::allowReassign,
    S::beginTaskList(2),
    S::requestStart(2),
    S::resolveExternalStart(2),
    S::commitDeliveryToDb(2),
    buggyAcceptLateOldResult(1),
  }

  val targetInv: bool = S::lateOldResultNeverOverwritesCurrentCommitInv

  run counterexampleTest =
    init
      .then(S::seedUnknownOldLaunch(S::ExtNotStarted))
      .then(S::reconcileOldRun)
      .then(S::operatorConfirmNotStarted)
      .then(S::allowReassign)
      .then(S::beginTaskList(2))
      .then(S::requestStart(2))
      .then(S::resolveExternalStart(2))
      .then(S::commitDeliveryToDb(2))
      .then(buggyAcceptLateOldResult(1))
      .expect(not(targetInv))
}
