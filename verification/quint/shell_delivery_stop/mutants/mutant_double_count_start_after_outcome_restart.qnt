// -*- mode: Quint; -*-
// 負対照ミュータント 7：外部結果判明後・DB 確定前（PhaseStartOutcomeKnown）の再起動で
// actual_starts_by_gen を二重加算してしまう欠陥（REQ-WS-033）。
// 破壊対象不変条件：restartCommitConsistencyInv

module mutant_double_count_start_after_outcome_restart {
  import shell_delivery_stop as S from "../shell_delivery_stop"

  action init: bool = S::init

  action buggyRestartAfterOutcomeDoubleCount: bool = all {
    S::phase == S::PhaseStartOutcomeKnown,
    S::db_committed_dispatch == S::None,
    S::phase' = S::PhaseHeld,
    S::current_gen' = S::current_gen,
    S::pending_delivery_key' = S::pending_delivery_key,
    S::external_fact' = S::ExtRunning,
    S::knowledge' = S::KnowUnknown,
    S::old_run_knowledge' = S::old_run_knowledge,
    S::gen1_restart_unreconciled' = (S::gen1_restart_unreconciled or (S::current_gen == 1)),
    S::reassign_allowed' = S::reassign_allowed,
    S::stop_requested' = false,
    S::stop_during_task_list' = false,
    S::stop_during_worker_start' = false,
    S::requests_at_stop' = 0,
    S::actual_starts_at_stop' = 0,
    S::external_dispatch' = S::external_dispatch,
    S::db_committed_gen' = S::None,
    S::db_committed_dispatch' = S::None,
    S::db_committed_key' = S::None,
    S::persisted_unconfirmed_key' = S::None,
    S::reopened_db_gen' = S::reopened_db_gen,
    S::reopened_db_dispatch' = S::reopened_db_dispatch,
    S::reopened_db_key' = S::reopened_db_key,
    S::committed_gens' = S::committed_gens,
    S::requests_by_gen' = S::requests_by_gen,
    // 欠陥：resolveExternalStart で計上済みの actual_starts_by_gen を再起動で二重加算する
    S::actual_starts_by_gen' = S::actual_starts_by_gen.put(
      S::current_gen,
      S::actual_starts_by_gen.get(S::current_gen) + 1
    ),
    S::late_old_rejected_count' = S::late_old_rejected_count,
    S::restarts_before_commit' = S::restarts_before_commit + 1,
    S::restarts_after_commit' = S::restarts_after_commit,
    S::redelivery_before_commit_count' = S::redelivery_before_commit_count,
    S::redelivery_count_at_last_restart' = S::redelivery_before_commit_count,
    S::last_restart_found_running' = true,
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
    S::resolveExternalStart(1),
    buggyRestartAfterOutcomeDoubleCount,
  }

  val targetInv: bool = S::restartCommitConsistencyInv

  run counterexampleTest =
    init
      .then(S::beginTaskList(1))
      .then(S::requestStart(1))
      .then(S::resolveExternalStart(1))
      .then(buggyRestartAfterOutcomeDoubleCount)
      .expect(not(targetInv))
}
