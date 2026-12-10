//! タスク投入・PR 紐付け・除外・優先度上書き・一時停止・手動完了・復帰・定期チェック遷移関数群。

use alloc::vec::Vec;

use crate::issue_set::{all_issues_closed, collect_unclosed_issues};
use crate::pool_queries::{
  find_task_index, has_active_issue_conflict, has_active_pr_conflict, has_duplicate_task_key, is_in_any_local_deque,
  option_pr_eq, remove_from_all_local_deques,
};
use crate::{
  DomainEffect, DomainError, DomainEvent, DurationSecs, EscalationReason, IssueNumber, PrNumber, PriorityTier,
  RepoPool, Task, TaskKey, TaskState, TimestampSecs, TransitionOutcome, WorkerSlotState,
};

/// 複数 Issue 束ね投入およびローカルタスク投入を行う。
///
/// 先頭の読み取り専用フェーズで `DuplicateTaskKey`・`IssueAlreadyOwned` を検査し、違反時は状態を変更せず拒否する。
pub fn enqueue_task(
  pool: &mut RepoPool,
  new_task_key: TaskKey,
  linked_issues: Vec<IssueNumber>,
  parent_issue: Option<IssueNumber>,
  blocked_by_issues: Vec<IssueNumber>,
  priority: PriorityTier,
) -> Result<TransitionOutcome, DomainError> {
  if has_duplicate_task_key(pool, new_task_key) {
    return Err(DomainError::DuplicateTaskKey);
  }
  let task = Task::new(new_task_key, &linked_issues, parent_issue, &blocked_by_issues, priority);
  if has_active_issue_conflict(pool, &task.linked_issues, None) {
    return Err(DomainError::IssueAlreadyOwned);
  }

  let initial_state = task.state;
  pool.tasks.push(task);
  if initial_state == TaskState::Queued {
    pool.global_queue.push_unique(new_task_key);
  }

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskEnqueued { task_key: new_task_key, initial_state });
  Ok(outcome)
}

/// 既存タスクへ PR 番号を紐付ける（別アクティブタスクとの重複時は `PrAlreadyLinked` で拒否）。
pub fn link_pr_to_task(
  pool: &mut RepoPool,
  task_key: TaskKey,
  pr_number: PrNumber,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  if has_active_pr_conflict(pool, pr_number, Some(task_idx)) {
    return Err(DomainError::PrAlreadyLinked);
  }
  if !option_pr_eq(pool.tasks[task_idx].pr_number, pr_number) {
    // マージ済み PR の状態（`AwaitingIssueClose`）を別 PR へ持ち越さない。
    if pool.tasks[task_idx].state == TaskState::AwaitingIssueClose {
      return Err(DomainError::InvalidStateTransition);
    }
    // 別 PR への付け替え時は旧 PR 固有の観測メタデータを持ち越さず（新 PR の観測・滞留判定を旧 PR の時刻で歪めない）、
    // 旧 PR を記録して遅延到着した旧 PR の観測を破棄する。
    if pool.tasks[task_idx].pr_number.is_some() {
      pool.tasks[task_idx].replaced_pr_number = pool.tasks[task_idx].pr_number;
    }
    pool.tasks[task_idx].pr_number = Some(pr_number);
    pool.tasks[task_idx].pr_updated_at = None;
    pool.tasks[task_idx].last_github_updated_at = None;
    pool.tasks[task_idx].last_observed_github_state = None;
  }

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::PrLinked { task_key, pr_number });
  Ok(outcome)
}

/// タスクの主状態を破壊せず一時除外フラグを有効化する。
pub fn exclude_task(pool: &mut RepoPool, task_key: TaskKey, by_label: bool) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  if by_label {
    pool.tasks[task_idx].excluded_by_label = true;
  } else {
    pool.tasks[task_idx].excluded_locally = true;
  }
  let excluded = pool.tasks[task_idx].is_excluded();
  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskExclusionChanged { task_key, excluded });
  Ok(outcome)
}

/// タスクの一時除外フラグを解除する（主状態は維持されたまま復帰する）。
pub fn unexclude_task(
  pool: &mut RepoPool,
  task_key: TaskKey,
  by_label: bool,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  if by_label {
    pool.tasks[task_idx].excluded_by_label = false;
  } else {
    pool.tasks[task_idx].excluded_locally = false;
  }
  let excluded = pool.tasks[task_idx].is_excluded();
  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskExclusionChanged { task_key, excluded });
  Ok(outcome)
}

/// タスクのローカル優先度上書きを設定する。
pub fn reprioritize_task(
  pool: &mut RepoPool,
  task_key: TaskKey,
  priority: PriorityTier,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  pool.tasks[task_idx].override_priority = Some(priority);
  let effective = pool.tasks[task_idx].effective_priority();
  // `MergeQueueRecovery` へ昇格したローカル在籍タスクはグローバルキューで最優先選択されるよう移管する（`REQ-WS-013`）。
  if effective == PriorityTier::MergeQueueRecovery && is_in_any_local_deque(pool, task_key) {
    remove_from_all_local_deques(pool, task_key);
    if pool.tasks[task_idx].state == TaskState::Queued {
      pool.global_queue.push_unique(task_key);
    }
  }
  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskPriorityUpdated { task_key, priority: effective });
  Ok(outcome)
}

/// リポジトリプールの一時停止・再開状態を設定する。
pub fn set_pool_paused(pool: &mut RepoPool, paused: bool) -> TransitionOutcome {
  pool.paused = paused;
  let mut i: usize = 0;
  while i < pool.slots.len() {
    if paused && pool.slots[i].state == WorkerSlotState::Busy {
      pool.slots[i].state = WorkerSlotState::Draining;
    } else if !paused && pool.slots[i].state == WorkerSlotState::Draining {
      pool.slots[i].state = WorkerSlotState::Busy;
    }
    i += 1;
  }
  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::PoolPauseChanged { paused });
  outcome
}

/// リポジトリプールを即時一時停止する。
pub fn pause_repo(pool: &mut RepoPool) -> TransitionOutcome {
  set_pool_paused(pool, true)
}

/// リポジトリプールの一時停止を解除して自動運転を再開する。
pub fn resume_repo(pool: &mut RepoPool) -> TransitionOutcome {
  set_pool_paused(pool, false)
}

/// `AwaitingIssueClose` 状態のタスクを担当中将の明示指示で `Completed` へ完了させる。
pub fn complete_awaiting_task_manually(
  pool: &mut RepoPool,
  task_key: TaskKey,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  if pool.tasks[task_idx].state != TaskState::AwaitingIssueClose {
    return Err(DomainError::InvalidStateTransition);
  }
  pool.tasks[task_idx].state = TaskState::Completed;
  pool.tasks[task_idx].retry.reset();
  pool.tasks[task_idx].unclosed_issue_notified = false;

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskStateChanged {
    task_key,
    from: TaskState::AwaitingIssueClose,
    to: TaskState::Completed,
  });
  Ok(outcome)
}

/// `Escalated` 状態のタスクを担当中将の明示指示で復帰させ、`attempts` を `0` へリセットする。
pub fn recover_escalated_task(pool: &mut RepoPool, task_key: TaskKey) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  if pool.tasks[task_idx].state != TaskState::Escalated {
    return Err(DomainError::InvalidStateTransition);
  }
  pool.tasks[task_idx].retry.reset();
  let next_state =
    if pool.tasks[task_idx].blocked_by_issues.is_empty() { TaskState::Queued } else { TaskState::Blocked };
  pool.tasks[task_idx].state = next_state;
  if next_state == TaskState::Queued {
    pool.global_queue.push_unique(task_key);
  }

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: TaskState::Escalated, to: next_state });
  Ok(outcome)
}

/// `AwaitingIssueClose` 状態のタスクについて `linked_issues` 全件の `CLOSED` 照合と閉じ漏れ通知を行う。
pub fn verify_merged_issue_closures(
  pool: &mut RepoPool,
  task_key: TaskKey,
  closed_issues: &[IssueNumber],
  issue_close_verify_grace_sec: DurationSecs,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  if pool.tasks[task_idx].state != TaskState::AwaitingIssueClose {
    return Err(DomainError::InvalidStateTransition);
  }

  let mut outcome = TransitionOutcome::empty();
  if all_issues_closed(&pool.tasks[task_idx].linked_issues, closed_issues) {
    pool.tasks[task_idx].state = TaskState::Completed;
    pool.tasks[task_idx].retry.reset();
    pool.tasks[task_idx].unclosed_issue_notified = false;
    outcome.push_event(DomainEvent::TaskStateChanged {
      task_key,
      from: TaskState::AwaitingIssueClose,
      to: TaskState::Completed,
    });
    return Ok(outcome);
  }

  let should_notify = match pool.tasks[task_idx].pr_merged_at {
    | Some(merged_at) => {
      !pool.tasks[task_idx].unclosed_issue_notified && now >= merged_at.saturating_add(issue_close_verify_grace_sec)
    },
    | None => false,
  };
  if should_notify {
    let unclosed = collect_unclosed_issues(&pool.tasks[task_idx].linked_issues, closed_issues);
    pool.tasks[task_idx].unclosed_issue_notified = true;
    outcome.push_event(DomainEvent::TaskEscalated { task_key, reason: EscalationReason::UnclosedIssuesAfterMerge });
    outcome.push_effect(DomainEffect::NotifyLieutenant {
      task_key,
      pr_number: pool.tasks[task_idx].pr_number,
      reason: EscalationReason::UnclosedIssuesAfterMerge,
      unclosed_issues: unclosed,
    });
  }
  Ok(outcome)
}

/// `Cooldown` 状態のタスクのうち `now >= next_retry_at` となったものを `Queued` または `Blocked` へ解除する。
pub fn tick_cooldown(pool: &mut RepoPool, now: TimestampSecs) -> TransitionOutcome {
  let mut outcome = TransitionOutcome::empty();
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    if pool.tasks[i].state == TaskState::Cooldown {
      let ready = match pool.tasks[i].retry.next_retry_at {
        | Some(at) => now >= at,
        | None => true,
      };
      if ready {
        let task_key = pool.tasks[i].key;
        let next_state =
          if pool.tasks[i].blocked_by_issues.is_empty() { TaskState::Queued } else { TaskState::Blocked };
        pool.tasks[i].state = next_state;
        pool.tasks[i].retry.next_retry_at = None;
        if next_state == TaskState::Queued {
          pool.global_queue.push_unique(task_key);
        }
        outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: TaskState::Cooldown, to: next_state });
      }
    }
    i += 1;
  }
  outcome
}

/// 関連 PR の無活動時間が `stale_pr_threshold_sec` を超過した `Queued` タスクを `StalePrRecovery` へ昇格する。
pub fn promote_stale_prs(
  pool: &mut RepoPool,
  stale_pr_threshold_sec: DurationSecs,
  now: TimestampSecs,
) -> TransitionOutcome {
  let mut outcome = TransitionOutcome::empty();
  let mut i: usize = 0;
  while i < pool.tasks.len() {
    if pool.tasks[i].state == TaskState::Queued
      && pool.tasks[i].pr_number.is_some()
      && pool.tasks[i].priority.rank() > PriorityTier::StalePrRecovery.rank()
      && let Some(updated_at) = pool.tasks[i].pr_updated_at
    {
      let elapsed = now.saturating_elapsed_since(updated_at);
      if elapsed > stale_pr_threshold_sec {
        pool.tasks[i].priority = PriorityTier::StalePrRecovery;
        outcome.push_event(DomainEvent::TaskPriorityUpdated {
          task_key: pool.tasks[i].key,
          priority: pool.tasks[i].effective_priority(),
        });
      }
    }
    i += 1;
  }
  outcome
}
