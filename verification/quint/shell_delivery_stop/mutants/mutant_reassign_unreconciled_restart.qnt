// -*- mode: Quint; -*-
// 負対照ミュータント 6：確定前再起動後の未照合配送（gen1_restart_unreconciled == true）のまま
// allowReassign を許可し、新世代（gen=2）を起動してしまう欠陥（REQ-WS-033）。
// 破壊対象不変条件：noNewGenBeforeReconcileOrWhileOldAliveInv

module mutant_reassign_unreconciled_restart {
  import shell_delivery_stop as S from "../shell_delivery_stop"

  action init: bool = S::init

  action buggyAllowReassignWhileUnreconciledRestart: bool = all {
    S::phase == S::PhaseHeld,
    S::gen1_restart_unreconciled,
    S::current_gen == 1,
    // 欠陥：reconcilePendingCommit を経ずに gen=2 への再割当を許可してしまう
    S::phase' = S::PhaseIdle,
    S::current_gen' = 2,
    S::pending_delivery_key' = 2,
    S::external_fact' = S::ExtNotStarted,
    S::knowledge' = S::KnowNotStarted,
    S::old_run_knowledge' = S::old_run_knowledge,
    S::gen1_restart_unreconciled' = S::gen1_restart_unreconciled,
    S::reassign_allowed' = true,
    S::stop_requested' = false,
    S::stop_during_task_list' = false,
    S::stop_during_worker_start' = false,
    S::requests_at_stop' = 0,
    S::actual_starts_at_stop' = 0,
    S::external_dispatch' = S::None,
    S::db_committed_gen' = S::db_committed_gen,
    S::db_committed_dispatch' = S::db_committed_dispatch,
    S::db_committed_key' = S::db_committed_key,
    S::persisted_unconfirmed_key' = S::None,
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
    S::last_restart_found_running' = false,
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
    S::beginTaskList(1),
    S::requestStart(1),
    S::restartBeforeDbCommit(true),
    buggyAllowReassignWhileUnreconciledRestart,
    S::beginTaskList(2),
    S::requestStart(2),
  }

  val targetInv: bool = S::noNewGenBeforeReconcileOrWhileOldAliveInv

  run counterexampleTest =
    init
      .then(S::beginTaskList(1))
      .then(S::requestStart(1))
      .then(S::restartBeforeDbCommit(true))
      .then(buggyAllowReassignWhileUnreconciledRestart)
      .then(S::beginTaskList(2))
      .then(S::requestStart(2))
      .expect(not(targetInv))
}
