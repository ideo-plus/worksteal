//! フェンシングトークン（`FencingEpoch`）検証と完了・状態更新遷移関数群。

use crate::issue_set::all_issues_closed;
use crate::pool_queries::{find_task_index, release_worker_slot};
use crate::{
  DomainError, DomainEvent, FencingEpoch, IssueNumber, RepoPool, TaskKey, TaskState, TimestampSecs, TransitionOutcome,
};

/// 完了報告・状態更新・push 入口の 3 経路で共通利用するフェンシング検証。
///
/// 有効リースが存在しない、または `epoch` が一致しない場合は必ず `Err(DomainError::StaleEpoch)` を返す。
pub fn verify_fencing(pool: &RepoPool, task_key: TaskKey, reported_epoch: FencingEpoch) -> Result<(), DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::StaleEpoch);
  };
  let Some(lease) = pool.tasks[task_idx].active_lease else {
    return Err(DomainError::StaleEpoch);
  };
  if lease.epoch != reported_epoch {
    return Err(DomainError::StaleEpoch);
  }
  Ok(())
}

/// フェンシング検証後にワーカー完了報告を適用する。
///
/// `linked_issues` が空または全件 `CLOSED` なら `Completed`、未クローズが残るなら `AwaitingIssueClose` へ遷移する。
pub fn verify_fencing_and_complete(
  pool: &mut RepoPool,
  task_key: TaskKey,
  reported_epoch: FencingEpoch,
  closed_issues: &[IssueNumber],
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  verify_fencing(pool, task_key, reported_epoch)?;
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::StaleEpoch);
  };
  let Some(lease) = pool.tasks[task_idx].active_lease else {
    return Err(DomainError::StaleEpoch);
  };
  let prev_state = pool.tasks[task_idx].state;
  let all_closed = all_issues_closed(&pool.tasks[task_idx].linked_issues, closed_issues);

  pool.tasks[task_idx].active_lease = None;
  release_worker_slot(pool, lease.worker_key);
  pool.global_queue.remove_key(task_key);

  let mut outcome = TransitionOutcome::empty();
  if all_closed {
    pool.tasks[task_idx].state = TaskState::Completed;
    pool.tasks[task_idx].retry.reset();
    pool.tasks[task_idx].unclosed_issue_notified = false;
    outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::Completed });
  } else {
    pool.tasks[task_idx].state = TaskState::AwaitingIssueClose;
    pool.tasks[task_idx].pr_merged_at = Some(now);
    pool.tasks[task_idx].unclosed_issue_notified = false;
    outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::AwaitingIssueClose });
  }
  Ok(outcome)
}

/// フェンシング検証後にワーカー状態更新（活動時刻の前進）を適用する。
pub fn verify_fencing_and_update_status(
  pool: &mut RepoPool,
  task_key: TaskKey,
  reported_epoch: FencingEpoch,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  verify_fencing(pool, task_key, reported_epoch)?;
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::StaleEpoch);
  };
  let Some(mut lease) = pool.tasks[task_idx].active_lease else {
    return Err(DomainError::StaleEpoch);
  };
  if now > lease.effective_activity_at {
    lease.effective_activity_at = now;
  }
  lease.grace_deadline = None;
  pool.tasks[task_idx].active_lease = Some(lease);

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::LeaseExtended {
    task_key,
    worker_key: lease.worker_key,
    effective_activity_at: lease.effective_activity_at,
  });
  Ok(outcome)
}
