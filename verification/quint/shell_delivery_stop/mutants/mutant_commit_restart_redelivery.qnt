// -*- mode: Quint; -*-
// 負対照ミュータント 3：DB 確定後の再起動で確定済み配送を再要求してしまう欠陥。
// 破壊対象不変条件：restartCommitConsistencyInv

module mutant_commit_restart_redelivery {
  import shell_delivery_stop as S from "../shell_delivery_stop"

  action init: bool = S::init

  action buggyRedeliverAfterCommit: bool = all {
    S::phase == S::PhaseCommitted,
    S::db_committed_dispatch != S::None,
    S::phase' = S::PhaseCommitted,
    S::current_gen' = S::current_gen,
    S::pending_delivery_key' = S::pending_delivery_key,
    S::external_fact' = S::external_fact,
    S::knowledge' = S::knowledge,
    S::old_run_knowledge' = S::old_run_knowledge,
    S::gen1_restart_unreconciled' = S::gen1_restart_unreconciled,
    S::reassign_allowed' = S::reassign_allowed,
    S::stop_requested' = false,
    S::stop_during_task_list' = false,
    S::stop_during_worker_start' = false,
    S::requests_at_stop' = 0,
    S::actual_starts_at_stop' = 0,
    S::external_dispatch' = S::external_dispatch,
    S::db_committed_gen' = S::db_committed_gen,
    S::db_committed_dispatch' = S::db_committed_dispatch,
    S::db_committed_key' = S::db_committed_key,
    S::persisted_unconfirmed_key' = S::persisted_unconfirmed_key,
    S::reopened_db_gen' = S::db_committed_gen,
    S::reopened_db_dispatch' = S::db_committed_dispatch,
    S::reopened_db_key' = S::db_committed_key,
    S::committed_gens' = S::committed_gens,
    // 欠陥：確定済み配送を再起動後に再要求する
    S::requests_by_gen' = S::requests_by_gen.put(S::current_gen, S::requests_by_gen.get(S::current_gen) + 1),
    S::actual_starts_by_gen' = S::actual_starts_by_gen,
    S::late_old_rejected_count' = S::late_old_rejected_count,
    S::restarts_before_commit' = S::restarts_before_commit,
    S::restarts_after_commit' = S::restarts_after_commit + 1,
    S::redelivery_before_commit_count' = S::redelivery_before_commit_count,
    S::redelivery_count_at_last_restart' = S::redelivery_count_at_last_restart,
    S::last_restart_found_running' = false,
    S::redelivery_after_commit_count' = S::redelivery_after_commit_count + 1,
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
    S::commitDeliveryToDb(1),
    buggyRedeliverAfterCommit,
  }

  val targetInv: bool = S::restartCommitConsistencyInv

  run counterexampleTest =
    init
      .then(S::beginTaskList(1))
      .then(S::requestStart(1))
      .then(S::resolveExternalStart(1))
      .then(S::commitDeliveryToDb(1))
      .then(buggyRedeliverAfterCommit)
      .expect(not(targetInv))
}
