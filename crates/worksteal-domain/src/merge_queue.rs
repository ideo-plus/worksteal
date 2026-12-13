//! GitHub 観測の冪等統合および Merge Queue 遷移関数群。

use alloc::vec::Vec;

use crate::issue_set::{all_issues_closed, filter_internal_blockers, normalize_issue_list};
use crate::pool_queries::{
  find_active_task_index_by_pr, find_slot_index, find_task_index, has_active_issue_conflict, has_active_pr_conflict,
  has_duplicate_task_key, option_pr_eq, promote_local_recovery_to_global, release_worker_slot,
  remove_from_all_local_deques, requeue_runnable_task, spill_local_deque_to_global,
};
use crate::task_ops::verify_merged_issue_closures;
use crate::{
  DomainEffect, DomainError, DomainEvent, DurationSecs, EjectionReason, EscalationReason, GitHubObservation,
  IssueNumber, ObservationSource, ObservedGitHubState, PrNumber, PriorityTier, RepoPool, RetryPolicy, Task, TaskKey,
  TaskState, TimestampSecs, TransitionOutcome, WorkerSlotState,
};

fn has_other_idle_worker(pool: &RepoPool, exclude_idx: usize) -> bool {
  let mut i: usize = 0;
  while i < pool.slots.len() {
    if i != exclude_idx && pool.slots[i].state == WorkerSlotState::Idle {
      return true;
    }
    i += 1;
  }
  false
}

fn task_monotonic_rank(state: TaskState) -> u8 {
  match state {
    | TaskState::Completed | TaskState::AwaitingIssueClose => 3,
    | TaskState::InMergeQueue => 1,
    | TaskState::Blocked | TaskState::Queued | TaskState::Assigned | TaskState::Cooldown | TaskState::Escalated => 0,
  }
}

/// `InMergeQueue` へ遷移させ、遷移を適用した場合に `true` を返す。
fn transition_task_to_merge_queue(
  pool: &mut RepoPool,
  task_idx: usize,
  obs_time: TimestampSecs,
  outcome: &mut TransitionOutcome,
) -> bool {
  let prev_state = pool.tasks[task_idx].state;
  let task_key = pool.tasks[task_idx].key;
  // `Escalated` は担当 Orca Bot の手動解決まで GitHub 観測で動かさない。
  if matches!(
    prev_state,
    TaskState::InMergeQueue | TaskState::AwaitingIssueClose | TaskState::Completed | TaskState::Escalated
  ) {
    outcome.push_event(DomainEvent::ObservationIgnored { task_key: Some(task_key) });
    return false;
  }

  if let Some(lease) = pool.tasks[task_idx].active_lease {
    pool.tasks[task_idx].active_lease = None;
    if let Some(slot_idx) = find_slot_index(pool, lease.worker_key) {
      pool.slots[slot_idx].state = WorkerSlotState::Idle;
      pool.slots[slot_idx].current_task = None;
      if has_other_idle_worker(pool, slot_idx) {
        spill_local_deque_to_global(pool, slot_idx);
      }
    }
  }
  pool.global_queue.remove_key(task_key);
  remove_from_all_local_deques(pool, task_key);
  pool.tasks[task_idx].state = TaskState::InMergeQueue;
  pool.tasks[task_idx].pr_updated_at = Some(obs_time);
  outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::InMergeQueue });
  true
}

fn transition_task_to_merged(
  pool: &mut RepoPool,
  task_idx: usize,
  closed_issues: &[IssueNumber],
  now: TimestampSecs,
  outcome: &mut TransitionOutcome,
) {
  let prev_state = pool.tasks[task_idx].state;
  let task_key = pool.tasks[task_idx].key;
  // `Escalated` は担当 Orca Bot の手動解決（`complete_escalated_task` など）まで GitHub 観測で動かさない。
  if matches!(prev_state, TaskState::Completed | TaskState::Escalated) {
    outcome.push_event(DomainEvent::ObservationIgnored { task_key: Some(task_key) });
    return;
  }

  if let Some(lease) = pool.tasks[task_idx].active_lease {
    pool.tasks[task_idx].active_lease = None;
    release_worker_slot(pool, lease.worker_key);
  }
  pool.global_queue.remove_key(task_key);
  remove_from_all_local_deques(pool, task_key);

  if all_issues_closed(&pool.tasks[task_idx].linked_issues, closed_issues) {
    pool.tasks[task_idx].state = TaskState::Completed;
    pool.tasks[task_idx].retry.reset();
    pool.tasks[task_idx].unclosed_issue_notified = false;
    outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::Completed });
  } else {
    pool.tasks[task_idx].state = TaskState::AwaitingIssueClose;
    if pool.tasks[task_idx].pr_merged_at.is_none() {
      pool.tasks[task_idx].pr_merged_at = Some(now);
      pool.tasks[task_idx].unclosed_issue_notified = false;
    }
    outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::AwaitingIssueClose });
  }
}

fn apply_ejection_to_task(
  pool: &mut RepoPool,
  task_idx: usize,
  target_pr: PrNumber,
  reason: EjectionReason,
  retry_cfg: &RetryPolicy,
  now: TimestampSecs,
  outcome: &mut TransitionOutcome,
) {
  let task_key = pool.tasks[task_idx].key;
  // 適用済みの脱落として記録し、同一時刻の `InMergeQueue` / `Ejected` 再送を破棄できるようにする。
  pool.tasks[task_idx].last_observed_github_state = Some(ObservedGitHubState::Ejected(reason));
  let attempts = pool.tasks[task_idx].retry.attempts.saturating_increment();
  pool.tasks[task_idx].retry.attempts = attempts;
  pool.tasks[task_idx].priority = PriorityTier::MergeQueueRecovery;
  outcome.push_event(DomainEvent::MergeQueueEjected { task_key, pr_number: target_pr, reason, attempts });

  if attempts.reached_limit(retry_cfg.limit()) {
    pool.tasks[task_idx].state = TaskState::Escalated;
    pool.tasks[task_idx].retry.next_retry_at = None;
    let esc_reason = EscalationReason::PoisonPill { attempts };
    outcome.push_event(DomainEvent::TaskStateChanged {
      task_key,
      from: TaskState::InMergeQueue,
      to: TaskState::Escalated,
    });
    outcome.push_event(DomainEvent::TaskEscalated { task_key, reason: esc_reason });
    outcome.push_effect(DomainEffect::NotifyLieutenant {
      task_key,
      pr_number: Some(target_pr),
      reason: esc_reason,
      unclosed_issues: Vec::new(),
    });
  } else {
    let backoff = retry_cfg.backoff_for_attempt(attempts);
    if backoff.get() == 0 {
      pool.tasks[task_idx].state = TaskState::Queued;
      pool.tasks[task_idx].retry.next_retry_at = None;
      pool.global_queue.push_unique(task_key);
      outcome.push_event(DomainEvent::TaskStateChanged {
        task_key,
        from: TaskState::InMergeQueue,
        to: TaskState::Queued,
      });
    } else {
      pool.tasks[task_idx].state = TaskState::Cooldown;
      pool.tasks[task_idx].retry.next_retry_at = Some(now.saturating_add(backoff));
      outcome.push_event(DomainEvent::TaskStateChanged {
        task_key,
        from: TaskState::InMergeQueue,
        to: TaskState::Cooldown,
      });
    }
  }
}

/// PR の GitHub Merge Queue 投入観測を適用し、担当ワーカーのリースを解放して `Idle` に戻す。
pub fn on_merge_queue_entered(
  pool: &mut RepoPool,
  pr_number: PrNumber,
  obs_time: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_active_task_index_by_pr(pool, pr_number) else {
    return Err(DomainError::TaskNotFound);
  };
  let mut outcome = TransitionOutcome::empty();
  if is_stale_direct_queue_entry(&pool.tasks[task_idx], obs_time) {
    outcome.push_event(DomainEvent::ObservationIgnored { task_key: Some(pool.tasks[task_idx].key) });
    return Ok(outcome);
  }
  if transition_task_to_merge_queue(pool, task_idx, obs_time, &mut outcome) {
    advance_observation_watermark(&mut pool.tasks[task_idx], obs_time, ObservedGitHubState::InMergeQueue);
  }
  Ok(outcome)
}

/// 直接 API の Merge Queue 投入観測が、適用済み観測より古い（または同一秒で逆行する）再送かを判定する。
fn is_stale_direct_queue_entry(target: &Task, obs_time: TimestampSecs) -> bool {
  match target.last_github_updated_at {
    | Some(prev_at) => {
      obs_time < prev_at
        || (obs_time == prev_at && is_same_second_regression(target, ObservedGitHubState::InMergeQueue))
    },
    | None => false,
  }
}

/// 直接 API 経由の観測で GitHub 観測ウォーターマークを前進させる（後退は行わない）。
///
/// Webhook / ポーリング経路と同じ順序比較を維持し、再投入より前の `Ejected` が遅延再送されても再適用されないようにする。
fn advance_observation_watermark(target: &mut Task, obs_time: TimestampSecs, observed: ObservedGitHubState) {
  let newer = match target.last_github_updated_at {
    | Some(prev_at) => obs_time > prev_at,
    | None => true,
  };
  if newer {
    target.last_github_updated_at = Some(obs_time);
    target.last_observed_github_state = Some(observed);
  }
}

/// Merge Queue マージ完了観測を適用し、Issue 全件クローズなら `Completed`、未クローズ残存なら `AwaitingIssueClose` へ遷移する。
pub fn on_merge_queue_merged(
  pool: &mut RepoPool,
  pr_number: PrNumber,
  closed_issues: &[IssueNumber],
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_active_task_index_by_pr(pool, pr_number) else {
    return Err(DomainError::TaskNotFound);
  };
  let mut outcome = TransitionOutcome::empty();
  transition_task_to_merged(pool, task_idx, closed_issues, now, &mut outcome);
  Ok(outcome)
}

/// Merge Queue 脱落・エラー観測を適用し、ポイズンピル上限未満ならバックオフ再投入、上限到達時は `Escalated` へ倒す。
pub fn on_merge_queue_ejected(
  pool: &mut RepoPool,
  pr_number: PrNumber,
  reason: EjectionReason,
  retry_policy: &RetryPolicy,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  let Some(task_idx) = find_active_task_index_by_pr(pool, pr_number) else {
    return Err(DomainError::TaskNotFound);
  };
  if pool.tasks[task_idx].state != TaskState::InMergeQueue {
    return Err(DomainError::InvalidStateTransition);
  }
  let mut outcome = TransitionOutcome::empty();
  apply_ejection_to_task(pool, task_idx, pr_number, reason, retry_policy, now, &mut outcome);
  Ok(outcome)
}

fn is_same_second_regression(task: &Task, observed_state: ObservedGitHubState) -> bool {
  let observed_rank = match task.last_observed_github_state {
    | Some(prev_state) => prev_state.monotonic_rank(),
    | None => 0,
  };
  let state_rank = task_monotonic_rank(task.state);
  let prev_rank = if observed_rank > state_rank { observed_rank } else { state_rank };
  let obs_rank = observed_state.monotonic_rank();
  if obs_rank < prev_rank {
    return true;
  }
  // 同一時刻・同一順位の `Ejected` は適用済み脱落の再送であり、失敗回数を二重加算しない。
  obs_rank == prev_rank && matches!(observed_state, ObservedGitHubState::Ejected(_))
}

fn is_stale_observation(task: &Task, obs: &GitHubObservation) -> bool {
  // 紐付け済み PR と異なる PR の観測は、付け替え前の旧 PR の遅延観測を含めて破棄する（PR の置き換えは
  // `link_pr_to_task` による明示操作のみで行う）。
  if let (Some(obs_pr), Some(current)) = (obs.pr_number, task.pr_number)
    && obs_pr.get() != current.get()
  {
    return true;
  }
  if obs.source == ObservationSource::GraphQlPoll
    && let Some(wh_at) = task.last_webhook_observed_at
    && obs.fetch_started_at < wh_at
  {
    return true;
  }
  match task.last_github_updated_at {
    | Some(prev_at) => {
      obs.github_updated_at < prev_at
        || (obs.github_updated_at == prev_at && is_same_second_regression(task, obs.observed_state))
    },
    | None => false,
  }
}

/// 現在の主状態では適用できないライフサイクル観測（`InMergeQueue`・`Escalated` 以外への `Ejected`、投入済み・
/// マージ済みへの `InMergeQueue`）かを判定する。
///
/// `Escalated` への `InMergeQueue`・`Merged`・`Ejected` はここでは破棄せず、メタデータと依存（`blocked_by_issues`）の
/// 同期だけを適用する。主状態の遷移は `transition_task_to_merge_queue`・`transition_task_to_merged`・
/// `apply_observed_state` が `Escalated` を無視することで抑止する（新しい外部依存を復帰前に取り込み、
/// `recover_escalated_task` が未解決依存のあるタスクを `Queued` にしないため）。こうした観測はメタデータ・各ウォーターマークを一切変更せずに破棄し、
/// 無視した観測が後続の正当な観測を古いものとして巻き添えで破棄しないようにする。
fn is_lifecycle_inapplicable(target: &Task, observed: ObservedGitHubState) -> bool {
  match observed {
    | ObservedGitHubState::Ejected(_) => !matches!(target.state, TaskState::InMergeQueue | TaskState::Escalated),
    | ObservedGitHubState::InMergeQueue => {
      matches!(target.state, TaskState::InMergeQueue | TaskState::AwaitingIssueClose | TaskState::Completed)
    },
    | ObservedGitHubState::Open | ObservedGitHubState::Merged => false,
  }
}

fn append_outcome(dst: &mut TransitionOutcome, src: TransitionOutcome) {
  let mut i: usize = 0;
  while i < src.events.len() {
    dst.push_event(src.events[i]);
    i += 1;
  }
  let mut j: usize = 0;
  while j < src.effects.len() {
    dst.push_effect(src.effects[j].duplicate());
    j += 1;
  }
}

fn apply_observed_state(
  pool: &mut RepoPool,
  task_idx: usize,
  obs: &GitHubObservation,
  retry_policy: &RetryPolicy,
  issue_close_verify_grace_sec: DurationSecs,
  now: TimestampSecs,
  outcome: &mut TransitionOutcome,
) -> Result<(), DomainError> {
  let task_key = pool.tasks[task_idx].key;
  match obs.observed_state {
    | ObservedGitHubState::Open => {
      if pool.tasks[task_idx].state == TaskState::AwaitingIssueClose {
        let sub = verify_merged_issue_closures(pool, task_key, &obs.closed_issues, issue_close_verify_grace_sec, now)?;
        append_outcome(outcome, sub);
      }
    },
    | ObservedGitHubState::InMergeQueue => {
      transition_task_to_merge_queue(pool, task_idx, obs.github_updated_at, outcome);
    },
    | ObservedGitHubState::Merged => {
      if pool.tasks[task_idx].state == TaskState::AwaitingIssueClose {
        let sub = verify_merged_issue_closures(pool, task_key, &obs.closed_issues, issue_close_verify_grace_sec, now)?;
        append_outcome(outcome, sub);
      } else {
        transition_task_to_merged(pool, task_idx, &obs.closed_issues, now, outcome);
        if pool.tasks[task_idx].state == TaskState::AwaitingIssueClose {
          let sub =
            verify_merged_issue_closures(pool, task_key, &obs.closed_issues, issue_close_verify_grace_sec, now)?;
          append_outcome(outcome, sub);
        }
      }
    },
    | ObservedGitHubState::Ejected(reason) => {
      if pool.tasks[task_idx].state == TaskState::InMergeQueue
        && let Some(pr_number) = pool.tasks[task_idx].pr_number
      {
        apply_ejection_to_task(pool, task_idx, pr_number, reason, retry_policy, now, outcome);
      } else {
        outcome.push_event(DomainEvent::ObservationIgnored { task_key: Some(task_key) });
      }
    },
  }
  Ok(())
}

/// 観測の順位（時刻・状態）を記録する。
fn record_observation_order(target: &mut Task, obs: &GitHubObservation) {
  target.last_github_updated_at = Some(obs.github_updated_at);
  target.last_observed_github_state = Some(obs.observed_state);
}

fn update_existing_task_metadata(
  pool: &mut RepoPool,
  task_idx: usize,
  obs: &GitHubObservation,
  norm_linked: Vec<IssueNumber>,
  outcome: &mut TransitionOutcome,
) {
  let task_key = pool.tasks[task_idx].key;
  if obs.source == ObservationSource::Webhook {
    let next_wh = match pool.tasks[task_idx].last_webhook_observed_at {
      | Some(prev) => {
        if prev > obs.fetch_started_at {
          prev
        } else {
          obs.fetch_started_at
        }
      },
      | None => obs.fetch_started_at,
    };
    pool.tasks[task_idx].last_webhook_observed_at = Some(next_wh);
  }
  record_observation_order(&mut pool.tasks[task_idx], obs);

  if !norm_linked.is_empty() {
    pool.tasks[task_idx].linked_issues = norm_linked;
    // 主状態に関わらず、新たに `linked_issues` へ取り込まれた依存を自己依存として `blocked_by_issues` から除く
    // （`sync_task_blocked_state` が早期復帰する `InMergeQueue` 等でも `WellFormed` 条件 6 を保つ）。
    let pruned = filter_internal_blockers(&pool.tasks[task_idx].linked_issues, &pool.tasks[task_idx].blocked_by_issues);
    pool.tasks[task_idx].blocked_by_issues = pruned;
  }
  if obs.parent_issue.is_some() {
    pool.tasks[task_idx].parent_issue = obs.parent_issue;
  }
  if let Some(pr) = obs.pr_number {
    if !option_pr_eq(pool.tasks[task_idx].pr_number, pr) {
      pool.tasks[task_idx].pr_number = Some(pr);
      outcome.push_event(DomainEvent::PrLinked { task_key, pr_number: pr });
    }
    pool.tasks[task_idx].pr_updated_at = Some(obs.github_updated_at);
  }
  if let Some(base_priority) = obs.base_priority
    && !matches!(pool.tasks[task_idx].priority, PriorityTier::MergeQueueRecovery | PriorityTier::StalePrRecovery)
    && pool.tasks[task_idx].priority != base_priority
  {
    pool.tasks[task_idx].priority = base_priority;
    outcome
      .push_event(DomainEvent::TaskPriorityUpdated { task_key, priority: pool.tasks[task_idx].effective_priority() });
    promote_local_recovery_to_global(pool, task_idx);
  }
}

fn sync_task_blocked_state(
  pool: &mut RepoPool,
  task_idx: usize,
  obs: &GitHubObservation,
  outcome: &mut TransitionOutcome,
) {
  // `Assigned` は観測で依存を増やさない（担当中の作業を守る）。`Completed` は依存を持ち越さない。
  if matches!(pool.tasks[task_idx].state, TaskState::Assigned | TaskState::Completed) {
    return;
  }
  let task_key = pool.tasks[task_idx].key;
  let next_blocked = filter_internal_blockers(&pool.tasks[task_idx].linked_issues, &obs.blocked_by_issues);
  pool.tasks[task_idx].blocked_by_issues = next_blocked;
  // `InMergeQueue` / `AwaitingIssueClose` は主状態を変えず、依存だけを観測のスナップショットへ更新する。
  // 取り込み済みの Issue が `linked_issues` から外れたときに外部依存として戻すためで、脱落後の `Cooldown` 解除で
  // 未解決依存を持つタスクを誤って `Queued` にしない。
  if matches!(pool.tasks[task_idx].state, TaskState::InMergeQueue | TaskState::AwaitingIssueClose) {
    return;
  }
  if pool.tasks[task_idx].state == TaskState::Blocked && pool.tasks[task_idx].blocked_by_issues.is_empty() {
    pool.tasks[task_idx].state = TaskState::Queued;
    requeue_runnable_task(pool, task_idx);
    outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: TaskState::Blocked, to: TaskState::Queued });
  } else if pool.tasks[task_idx].state == TaskState::Queued && !pool.tasks[task_idx].blocked_by_issues.is_empty() {
    pool.tasks[task_idx].state = TaskState::Blocked;
    pool.global_queue.remove_key(task_key);
    outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: TaskState::Queued, to: TaskState::Blocked });
  }
}

fn apply_observation_to_existing(
  pool: &mut RepoPool,
  task_idx: usize,
  obs: &GitHubObservation,
  retry_policy: &RetryPolicy,
  issue_close_verify_grace_sec: DurationSecs,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  let task_key = pool.tasks[task_idx].key;
  if is_stale_observation(&pool.tasks[task_idx], obs)
    || pool.tasks[task_idx].state == TaskState::Completed
    || is_lifecycle_inapplicable(&pool.tasks[task_idx], obs.observed_state)
  {
    let mut outcome = TransitionOutcome::empty();
    outcome.push_event(DomainEvent::ObservationIgnored { task_key: Some(task_key) });
    return Ok(outcome);
  }

  let norm_linked = if obs.linked_issues.is_empty() { Vec::new() } else { normalize_issue_list(&obs.linked_issues) };
  if !norm_linked.is_empty() && has_active_issue_conflict(pool, &norm_linked, Some(task_idx)) {
    return Err(DomainError::IssueAlreadyOwned);
  }
  if let Some(pr) = obs.pr_number
    && has_active_pr_conflict(pool, pr, Some(task_idx))
  {
    return Err(DomainError::PrAlreadyLinked);
  }

  let mut outcome = TransitionOutcome::empty();
  update_existing_task_metadata(pool, task_idx, obs, norm_linked, &mut outcome);
  sync_task_blocked_state(pool, task_idx, obs, &mut outcome);
  apply_observed_state(pool, task_idx, obs, retry_policy, issue_close_verify_grace_sec, now, &mut outcome)?;
  // `Ejected` で `InMergeQueue` を離れたタスクへ同一スナップショットの依存を反映し、`Cooldown` 解除後の誤割当を防ぐ。
  sync_task_blocked_state(pool, task_idx, obs, &mut outcome);
  Ok(outcome)
}

/// Webhook と定期 GraphQL ポーリングの共通観測型 `GitHubObservation` を冪等に適用する。
pub fn apply_github_observation(
  pool: &mut RepoPool,
  new_task_key: TaskKey,
  obs: GitHubObservation,
  retry_policy: &RetryPolicy,
  issue_close_verify_grace_sec: DurationSecs,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  if let Some(existing_key) = obs.task_key {
    let Some(task_idx) = find_task_index(pool, existing_key) else {
      return Err(DomainError::TaskNotFound);
    };
    return apply_observation_to_existing(pool, task_idx, &obs, retry_policy, issue_close_verify_grace_sec, now);
  }

  if has_duplicate_task_key(pool, new_task_key) {
    return Err(DomainError::DuplicateTaskKey);
  }
  let base_priority = match obs.base_priority {
    | Some(p) => p,
    | None => PriorityTier::Normal,
  };
  let mut task = Task::new(new_task_key, &obs.linked_issues, obs.parent_issue, &obs.blocked_by_issues, base_priority);
  if has_active_issue_conflict(pool, &task.linked_issues, None) {
    return Err(DomainError::IssueAlreadyOwned);
  }
  if let Some(pr) = obs.pr_number
    && has_active_pr_conflict(pool, pr, None)
  {
    return Err(DomainError::PrAlreadyLinked);
  }

  if let Some(pr) = obs.pr_number {
    task.pr_number = Some(pr);
    task.pr_updated_at = Some(obs.github_updated_at);
  }
  // 新規タスクは `InMergeQueue` でないため `Ejected` は適用されない。無視される脱落は順位として記録しない。
  if !matches!(obs.observed_state, ObservedGitHubState::Ejected(_)) {
    record_observation_order(&mut task, &obs);
  }
  if obs.source == ObservationSource::Webhook {
    task.last_webhook_observed_at = Some(obs.fetch_started_at);
  }

  let initial_state = task.state;
  let task_idx = pool.tasks.len();
  pool.tasks.push(task);
  if initial_state == TaskState::Queued {
    pool.global_queue.push_unique(new_task_key);
  }

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskEnqueued { task_key: new_task_key, initial_state });
  if let Some(pr_number) = obs.pr_number {
    outcome.push_event(DomainEvent::PrLinked { task_key: new_task_key, pr_number });
  }
  apply_observed_state(pool, task_idx, &obs, retry_policy, issue_close_verify_grace_sec, now, &mut outcome)?;
  Ok(outcome)
}
