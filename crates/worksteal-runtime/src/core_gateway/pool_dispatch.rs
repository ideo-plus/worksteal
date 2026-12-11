//! プール 1 個に閉じたコマンドを、ドメインの遷移関数へ振り分ける。

use worksteal_domain::{
  FencingEpoch, GlobalHostBudget, RepoPool, TimestampSecs, TransitionOutcome, WorkerKey, apply_github_observation,
  complete_awaiting_task_manually, complete_escalated_task, enqueue_task, escalate_task, evaluate_heartbeat,
  exclude_task, link_pr_to_task, on_merge_queue_ejected, on_merge_queue_entered, on_merge_queue_merged,
  promote_stale_prs, recover_escalated_task, reprioritize_task, schedule_and_steal, schedule_next, steal_task,
  tick_cooldown, unexclude_task, verify_fencing_and_complete, verify_fencing_and_update_status,
  verify_merged_issue_closures,
};

use super::{FencedReport, GatewayError, ObservationCommand, TaskCommand, TickCommand, WorkerCommand};
use crate::{KeyInternTable, WorkerId};

pub(super) fn apply_task(
  pool: &mut RepoPool,
  command: TaskCommand,
  interns: &KeyInternTable,
  now: TimestampSecs,
) -> Result<TransitionOutcome, GatewayError> {
  let outcome = match command {
    | TaskCommand::Enqueue { key, linked_issues, parent_issue, blocked_by_issues, priority } => {
      enqueue_task(pool, key, linked_issues, parent_issue, blocked_by_issues, priority)
    },
    | TaskCommand::LinkPr { task, pr } => link_pr_to_task(pool, task, pr),
    | TaskCommand::Exclude { task, by_label } => exclude_task(pool, task, by_label),
    | TaskCommand::Unexclude { task, by_label } => unexclude_task(pool, task, by_label),
    | TaskCommand::Reprioritize { task, priority } => reprioritize_task(pool, task, priority),
    | TaskCommand::CompleteAwaitingManually { task } => complete_awaiting_task_manually(pool, task),
    | TaskCommand::RecoverEscalated { task } => recover_escalated_task(pool, task),
    | TaskCommand::Escalate { task, cause } => escalate_task(pool, task, cause),
    | TaskCommand::CompleteEscalated { task } => complete_escalated_task(pool, task),
    | TaskCommand::EnqueueLocal { worker, task } => {
      let worker_key = worker_key_of(interns, &worker)?;
      pool.enqueue_local_task(worker_key, task).map(|()| TransitionOutcome::empty())
    },
    | TaskCommand::VerifyMergedIssueClosures { task, closed_issues, grace } => {
      verify_merged_issue_closures(pool, task, &closed_issues, grace, now)
    },
  };
  Ok(outcome?)
}

pub(super) fn apply_observation(
  pool: &mut RepoPool,
  command: ObservationCommand,
  now: TimestampSecs,
) -> Result<TransitionOutcome, GatewayError> {
  let outcome = match command {
    | ObservationCommand::Apply { new_task_key, observation, retry_policy, grace } => {
      apply_github_observation(pool, new_task_key, observation, &retry_policy, grace, now)
    },
    | ObservationCommand::MergeQueueEntered { pr } => on_merge_queue_entered(pool, pr, now),
    | ObservationCommand::MergeQueueMerged { pr, closed_issues } => {
      on_merge_queue_merged(pool, pr, &closed_issues, now)
    },
    | ObservationCommand::MergeQueueEjected { pr, reason, retry_policy } => {
      on_merge_queue_ejected(pool, pr, reason, &retry_policy, now)
    },
  };
  Ok(outcome?)
}

pub(super) fn apply_fenced(
  pool: &mut RepoPool,
  report: FencedReport,
  now: TimestampSecs,
) -> Result<TransitionOutcome, GatewayError> {
  let outcome = match report {
    | FencedReport::Complete { task, epoch, closed_issues } => {
      verify_fencing_and_complete(pool, task, epoch, &closed_issues, now)
    },
    | FencedReport::UpdateStatus { task, epoch } => verify_fencing_and_update_status(pool, task, epoch, now),
  };
  Ok(outcome?)
}

pub(super) fn apply_worker(
  pool: &mut RepoPool,
  command: WorkerCommand,
  interns: &KeyInternTable,
  now: TimestampSecs,
) -> Result<TransitionOutcome, GatewayError> {
  match command {
    | WorkerCommand::RecoverFaulted { worker } => {
      pool.recover_faulted_worker(worker_key_of(interns, &worker)?)?;
      Ok(TransitionOutcome::empty())
    },
    | WorkerCommand::EvaluateHeartbeat { worker, signal, heartbeat_policy, retry_policy } => {
      let worker_key = worker_key_of(interns, &worker)?;
      Ok(evaluate_heartbeat(pool, worker_key, signal, &heartbeat_policy, &retry_policy, now)?)
    },
  }
}

pub(super) fn apply_tick(
  pool: &mut RepoPool,
  command: TickCommand,
  interns: &KeyInternTable,
  (budget, global_paused): (&GlobalHostBudget, bool),
  next_epoch: &mut FencingEpoch,
  now: TimestampSecs,
) -> Result<TransitionOutcome, GatewayError> {
  let outcome = match command {
    | TickCommand::TickCooldown => tick_cooldown(pool, now),
    | TickCommand::PromoteStalePrs { threshold } => promote_stale_prs(pool, threshold, now),
    | TickCommand::ScheduleNext { worker } => {
      schedule_next(pool, worker_key_of(interns, &worker)?, budget, global_paused, next_epoch, now)?
    },
    | TickCommand::Steal { worker } => {
      steal_task(pool, worker_key_of(interns, &worker)?, budget, global_paused, next_epoch, now)?
    },
    | TickCommand::ScheduleAndSteal => schedule_and_steal(pool, budget, global_paused, next_epoch, now)?,
    | TickCommand::ScheduleOne { worker } => {
      schedule_one(pool, worker_key_of(interns, &worker)?, (budget, global_paused), next_epoch, now)?
    },
  };
  Ok(outcome)
}

/// `schedule_and_steal` の 1 スロット分：割り当てられず空きがあれば同じプールから盗む。
fn schedule_one(
  pool: &mut RepoPool,
  worker_key: WorkerKey,
  (budget, global_paused): (&GlobalHostBudget, bool),
  next_epoch: &mut FencingEpoch,
  now: TimestampSecs,
) -> Result<TransitionOutcome, worksteal_domain::DomainError> {
  let scheduled = schedule_next(pool, worker_key, budget, global_paused, next_epoch, now)?;
  if !scheduled.effects.is_empty() || pool.busy_count() >= pool.max_workers.as_usize() {
    return Ok(scheduled);
  }
  steal_task(pool, worker_key, budget, global_paused, next_epoch, now)
}

fn worker_key_of(interns: &KeyInternTable, worker: &WorkerId) -> Result<WorkerKey, GatewayError> {
  interns.worker_key(worker).ok_or_else(|| GatewayError::UnknownWorker(worker.clone()))
}
