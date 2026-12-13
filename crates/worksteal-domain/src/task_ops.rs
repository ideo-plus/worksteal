//! タスク投入・PR 紐付け・除外・優先度上書き・一時停止・手動完了・復帰・定期チェック遷移関数群。

use alloc::vec::Vec;

use crate::issue_set::{all_issues_closed, collect_unclosed_issues};
use crate::pool_queries::{
  find_task_index, has_active_issue_conflict, has_active_pr_conflict, has_duplicate_task_key, option_pr_eq,
  promote_local_recovery_to_global, release_worker_slot, remove_from_all_local_deques, requeue_runnable_task,
};
use crate::{
  DomainEffect, DomainError, DomainEvent, DurationSecs, EscalationReason, ExternalEscalationCause, IssueNumber,
  PrNumber, PriorityTier, RepoPool, Task, TaskKey, TaskState, TimestampSecs, TransitionOutcome, WorkerSlotState,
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
    // Merge Queue 在籍・マージ済み PR の状態（`InMergeQueue` / `AwaitingIssueClose`）を別 PR へ持ち越さない。
    if matches!(pool.tasks[task_idx].state, TaskState::InMergeQueue | TaskState::AwaitingIssueClose) {
      return Err(DomainError::InvalidStateTransition);
    }
    // 別 PR への付け替え時は旧 PR 固有の観測メタデータを持ち越さない（新 PR の観測・滞留判定を旧 PR の時刻で歪めない）。
    // 付け替え後に遅延到着した旧 PR の観測は、現 PR と異なる PR の観測として `apply_github_observation` が破棄する。
    pool.tasks[task_idx].pr_number = Some(pr_number);
    pool.tasks[task_idx].pr_updated_at = None;
    pool.tasks[task_idx].last_github_updated_at = None;
    pool.tasks[task_idx].last_observed_github_state = None;
    // 旧 PR のマージ時刻と閉じ漏れ通知済みフラグを持ち越さない（新 PR のマージで猶予と通知をやり直す）。
    pool.tasks[task_idx].pr_merged_at = None;
    pool.tasks[task_idx].unclosed_issue_notified = false;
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
  promote_local_recovery_to_global(pool, task_idx);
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

/// `AwaitingIssueClose` 状態のタスクを担当 Orca Bot の明示指示で `Completed` へ完了させる。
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

/// `Escalated` 状態のタスクを担当 Orca Bot の明示指示で復帰させ、`attempts` を `0` へリセットする。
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
    // `escalate_task` が `LocalDeque` に残したタスクは、`GlobalPriorityQueue` と二重在籍させない。
    requeue_runnable_task(pool, task_idx);
  }

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: TaskState::Escalated, to: next_state });
  Ok(outcome)
}

/// 外部の判定（禁止操作の要求・引き継ぎ不能な未 push 差分）でタスクを `Escalated` へ倒し、担当 Orca Bot へ通知する。
///
/// 検査順は `TaskNotFound` → `InvalidStateTransition`（`Completed` / `Escalated`）とし、すべて状態を変更する前に判定する。
/// 受理時は有効リースを外して担当スロットを `Idle` へ戻し（`InterruptWorker` を発行）、`global_queue` から除く。
/// `attempts` と `next_epoch` は変えず、`LocalDeque` にある場合は残す（選択対象外の状態なので割り当てられない。復帰時は
/// `requeue_runnable_task` で `LocalDeque` 在籍のまま再投入し、完了時は `LocalDeque` から除く）。
pub fn escalate_task(
  pool: &mut RepoPool,
  task_key: TaskKey,
  cause: ExternalEscalationCause,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  let prev_state = pool.tasks[task_idx].state;
  if matches!(prev_state, TaskState::Completed | TaskState::Escalated) {
    return Err(DomainError::InvalidStateTransition);
  }
  let reason = cause.escalation_reason();
  let mut outcome = TransitionOutcome::empty();
  if let Some(lease) = pool.tasks[task_idx].active_lease {
    pool.tasks[task_idx].active_lease = None;
    release_worker_slot(pool, lease.worker_key);
    outcome.push_effect(DomainEffect::InterruptWorker {
      worker_key: lease.worker_key,
      task_key,
      stale_epoch: lease.epoch,
    });
  }
  pool.global_queue.remove_key(task_key);
  pool.tasks[task_idx].state = TaskState::Escalated;
  pool.tasks[task_idx].retry.next_retry_at = None;

  outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::Escalated });
  outcome.push_event(DomainEvent::TaskEscalated { task_key, reason });
  outcome.push_effect(DomainEffect::NotifyLieutenant {
    task_key,
    pr_number: pool.tasks[task_idx].pr_number,
    reason,
    unclosed_issues: Vec::new(),
  });
  Ok(outcome)
}

/// `Escalated` 状態のタスクを担当 Orca Bot の明示指示で `Completed` へ完了させ、`attempts` を `0` へリセットする。
///
/// `GlobalPriorityQueue` とすべての `LocalDeque` から除く（`Completed` のタスクをキューへ残さない）。
pub fn complete_escalated_task(pool: &mut RepoPool, task_key: TaskKey) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  if pool.tasks[task_idx].state != TaskState::Escalated {
    return Err(DomainError::InvalidStateTransition);
  }
  pool.tasks[task_idx].state = TaskState::Completed;
  pool.tasks[task_idx].retry.reset();
  pool.tasks[task_idx].unclosed_issue_notified = false;
  pool.global_queue.remove_key(task_key);
  remove_from_all_local_deques(pool, task_key);

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: TaskState::Escalated, to: TaskState::Completed });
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
