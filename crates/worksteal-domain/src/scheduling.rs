//! 複合ハートビート評価および 2 層キューのスケジューリング・スティーリング遷移関数群。

use alloc::vec::Vec;

use crate::pool_queries::{find_slot_index, find_task_index, spill_local_deque_to_global};
use crate::{
  CompositeHeartbeatSignal, DomainEffect, DomainError, DomainEvent, EscalationReason, FencingEpoch, GlobalHostBudget,
  HeartbeatPolicy, Lease, OrcaWorkerStatus, PriorityTier, RepoPool, RetryPolicy, TaskState, TimestampSecs,
  TransitionOutcome, WorkerKey, WorkerSlotState,
};

fn fault_worker_and_release(
  pool: &mut RepoPool,
  slot_idx: usize,
  task_idx: usize,
  lease: Lease,
  retry_cfg: &RetryPolicy,
  now: TimestampSecs,
) -> TransitionOutcome {
  let worker_key = pool.slots[slot_idx].worker_key;
  let task_key = pool.tasks[task_idx].key;
  let prev_state = pool.tasks[task_idx].state;

  pool.slots[slot_idx].state = WorkerSlotState::Faulted;
  pool.slots[slot_idx].current_task = None;
  spill_local_deque_to_global(pool, slot_idx);
  pool.tasks[task_idx].active_lease = None;

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::WorkerFaulted { worker_key, task_key });
  outcome.push_effect(DomainEffect::InterruptWorker { worker_key, task_key, stale_epoch: lease.epoch });

  let attempts = pool.tasks[task_idx].retry.attempts.saturating_increment();
  pool.tasks[task_idx].retry.attempts = attempts;
  if attempts.reached_limit(retry_cfg.limit()) {
    pool.tasks[task_idx].state = TaskState::Escalated;
    pool.tasks[task_idx].retry.next_retry_at = None;
    let reason = EscalationReason::PoisonPill { attempts };
    outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::Escalated });
    outcome.push_event(DomainEvent::TaskEscalated { task_key, reason });
    outcome.push_effect(DomainEffect::NotifyLieutenant {
      task_key,
      pr_number: pool.tasks[task_idx].pr_number,
      reason,
      unclosed_issues: Vec::new(),
    });
  } else {
    let backoff = retry_cfg.backoff_for_attempt(attempts);
    if backoff.get() == 0 {
      pool.tasks[task_idx].state = TaskState::Queued;
      pool.tasks[task_idx].retry.next_retry_at = None;
      pool.global_queue.push_unique(task_key);
      outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::Queued });
    } else {
      pool.tasks[task_idx].state = TaskState::Cooldown;
      pool.tasks[task_idx].retry.next_retry_at = Some(now.saturating_add(backoff));
      outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::Cooldown });
    }
  }
  outcome
}

fn is_fast_fail_signal(signal: CompositeHeartbeatSignal, hb_policy: &HeartbeatPolicy) -> bool {
  (signal.orca_status == OrcaWorkerStatus::QuotaPaused && hb_policy.fast_fail_on_quota_429)
    || (signal.orca_status == OrcaWorkerStatus::Errored && hb_policy.fast_fail_on_process_exit)
}

fn should_extend_lease(signal: CompositeHeartbeatSignal, hb_policy: &HeartbeatPolicy) -> bool {
  signal.orca_status == OrcaWorkerStatus::Working
    && ((signal.has_worktree_process && hb_policy.extend_on_worktree_process)
      || (signal.has_heavy_queue_job && hb_policy.extend_on_heavy_queue))
}

fn evaluate_idle_or_completed_grace(
  pool: &mut RepoPool,
  slot_idx: usize,
  task_idx: usize,
  mut lease: Lease,
  hb_policy: &HeartbeatPolicy,
  retry_policy: &RetryPolicy,
  now: TimestampSecs,
) -> TransitionOutcome {
  if let Some(deadline) = lease.grace_deadline {
    // Quint の `heartbeatExpireLease` と同じく、猶予期限を厳密に過ぎたときだけ失効させる。
    if now > deadline {
      return fault_worker_and_release(pool, slot_idx, task_idx, lease, retry_policy, now);
    }
    return TransitionOutcome::empty();
  }
  let deadline = now.saturating_add(hb_policy.grace_period_sec);
  let worker_key = lease.worker_key;
  let task_key = lease.task_key;
  lease.grace_deadline = Some(deadline);
  pool.tasks[task_idx].active_lease = Some(lease);
  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::GraceDeadlineArmed { task_key, worker_key, deadline });
  outcome
}

/// 複合ハートビート（fast-fail・活動前進によるリース延長・`Idle`/`Completed` 猶予・無活動失効）を評価する。
pub fn evaluate_heartbeat(
  pool: &mut RepoPool,
  worker_key: WorkerKey,
  signal: CompositeHeartbeatSignal,
  hb_policy: &HeartbeatPolicy,
  retry_policy: &RetryPolicy,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  let Some(slot_idx) = find_slot_index(pool, worker_key) else {
    return Err(DomainError::WorkerNotFound);
  };
  if !matches!(pool.slots[slot_idx].state, WorkerSlotState::Busy | WorkerSlotState::Draining) {
    return Ok(TransitionOutcome::empty());
  }
  let Some(task_key) = pool.slots[slot_idx].current_task else {
    return Ok(TransitionOutcome::empty());
  };
  let Some(task_idx) = find_task_index(pool, task_key) else {
    return Err(DomainError::TaskNotFound);
  };
  let Some(mut lease) = pool.tasks[task_idx].active_lease else {
    return Err(DomainError::StaleEpoch);
  };

  if is_fast_fail_signal(signal, hb_policy) {
    return Ok(fault_worker_and_release(pool, slot_idx, task_idx, lease, retry_policy, now));
  }

  if should_extend_lease(signal, hb_policy) {
    if now > lease.effective_activity_at {
      lease.effective_activity_at = now;
    }
    lease.grace_deadline = None;
    pool.tasks[task_idx].active_lease = Some(lease);
    let mut outcome = TransitionOutcome::empty();
    outcome.push_event(DomainEvent::LeaseExtended {
      task_key,
      worker_key,
      effective_activity_at: lease.effective_activity_at,
    });
    return Ok(outcome);
  }

  let has_external_proc = (signal.has_worktree_process && hb_policy.extend_on_worktree_process)
    || (signal.has_heavy_queue_job && hb_policy.extend_on_heavy_queue);
  // 無活動閾値超過は `Idle` / `Completed` 猶予より先に判定する（`REQ-WS-017` はいずれかの条件成立で失効）。
  let elapsed = now.saturating_elapsed_since(lease.effective_activity_at);
  if !has_external_proc && elapsed > hb_policy.total_inactivity_limit() {
    return Ok(fault_worker_and_release(pool, slot_idx, task_idx, lease, retry_policy, now));
  }

  if !has_external_proc && matches!(signal.orca_status, OrcaWorkerStatus::Idle | OrcaWorkerStatus::Completed) {
    return Ok(evaluate_idle_or_completed_grace(pool, slot_idx, task_idx, lease, hb_policy, retry_policy, now));
  }

  Ok(TransitionOutcome::empty())
}

fn pick_merge_queue_recovery_from_global(pool: &RepoPool) -> Option<usize> {
  let mut i: usize = 0;
  while i < pool.global_queue.entries.len() {
    let key = pool.global_queue.entries[i];
    if let Some(task_idx) = find_task_index(pool, key)
      && pool.tasks[task_idx].is_schedulable()
      && pool.tasks[task_idx].effective_priority() == PriorityTier::MergeQueueRecovery
    {
      return Some(task_idx);
    }
    i += 1;
  }
  None
}

fn pick_from_local_deque(pool: &RepoPool, slot_idx: usize) -> Option<usize> {
  let mut i: usize = 0;
  while i < pool.slots[slot_idx].local_deque.entries.len() {
    let key = pool.slots[slot_idx].local_deque.entries[i];
    if let Some(task_idx) = find_task_index(pool, key)
      && pool.tasks[task_idx].is_schedulable()
    {
      return Some(task_idx);
    }
    i += 1;
  }
  None
}

fn pick_best_from_global(pool: &RepoPool) -> Option<usize> {
  let mut best_idx: Option<usize> = None;
  let mut best_rank: u8 = 255;
  let mut i: usize = 0;
  while i < pool.global_queue.entries.len() {
    let key = pool.global_queue.entries[i];
    if let Some(task_idx) = find_task_index(pool, key)
      && pool.tasks[task_idx].is_schedulable()
    {
      let rank = pool.tasks[task_idx].effective_priority().rank();
      if rank < best_rank {
        best_rank = rank;
        best_idx = Some(task_idx);
      }
    }
    i += 1;
  }
  best_idx
}

fn assign_task_to_slot(
  pool: &mut RepoPool,
  slot_idx: usize,
  task_idx: usize,
  next_epoch: &mut FencingEpoch,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  let epoch = *next_epoch;
  let advanced = epoch.checked_next()?;
  *next_epoch = advanced;

  let worker_key = pool.slots[slot_idx].worker_key;
  let task_key = pool.tasks[task_idx].key;
  let prev_state = pool.tasks[task_idx].state;
  let is_resume = pool.tasks[task_idx].retry.attempts.get() > 0 || pool.tasks[task_idx].pr_number.is_some();

  pool.global_queue.remove_key(task_key);
  let mut s: usize = 0;
  while s < pool.slots.len() {
    pool.slots[s].local_deque.remove_key(task_key);
    s += 1;
  }

  pool.tasks[task_idx].state = TaskState::Assigned;
  pool.tasks[task_idx].active_lease = Some(Lease::new(worker_key, task_key, epoch, now));
  pool.slots[slot_idx].state = WorkerSlotState::Busy;
  pool.slots[slot_idx].current_task = Some(task_key);

  let mut outcome = TransitionOutcome::empty();
  outcome.push_event(DomainEvent::TaskStateChanged { task_key, from: prev_state, to: TaskState::Assigned });
  outcome.push_event(DomainEvent::TaskAssigned { task_key, worker_key, epoch });
  if is_resume {
    outcome.push_effect(DomainEffect::ResumeWorker { worker_key, task_key, epoch });
  } else {
    outcome.push_effect(DomainEffect::SpawnWorker { worker_key, task_key, epoch });
  }
  Ok(outcome)
}

/// 指定ワーカーへ優先順（`MergeQueueRecovery` → 自身 `LocalDeque` → `GlobalPriorityQueue`）で次タスクを割り当てる。
pub fn schedule_next(
  pool: &mut RepoPool,
  worker_key: WorkerKey,
  host_budget: &GlobalHostBudget,
  global_paused: bool,
  next_epoch: &mut FencingEpoch,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  if global_paused || pool.paused || !host_budget.allows_dispatch() {
    return Ok(TransitionOutcome::empty());
  }
  let Some(slot_idx) = find_slot_index(pool, worker_key) else {
    return Err(DomainError::WorkerNotFound);
  };
  if pool.slots[slot_idx].state != WorkerSlotState::Idle || pool.busy_count() >= pool.max_workers.as_usize() {
    return Ok(TransitionOutcome::empty());
  }

  let candidate = if let Some(idx) = pick_merge_queue_recovery_from_global(pool) {
    Some(idx)
  } else if let Some(idx) = pick_from_local_deque(pool, slot_idx) {
    Some(idx)
  } else {
    pick_best_from_global(pool)
  };

  let Some(task_idx) = candidate else {
    return Ok(TransitionOutcome::empty());
  };
  assign_task_to_slot(pool, slot_idx, task_idx, next_epoch, now)
}

/// 同一 `RepoPool` 内の他ワーカーの `LocalDeque` から実行可能タスクをスティールして割り当てる。
pub fn steal_task(
  pool: &mut RepoPool,
  thief_worker_key: WorkerKey,
  host_budget: &GlobalHostBudget,
  global_paused: bool,
  next_epoch: &mut FencingEpoch,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  if global_paused || pool.paused || !host_budget.allows_dispatch() {
    return Ok(TransitionOutcome::empty());
  }
  let Some(thief_idx) = find_slot_index(pool, thief_worker_key) else {
    return Err(DomainError::WorkerNotFound);
  };
  if pool.slots[thief_idx].state != WorkerSlotState::Idle || pool.busy_count() >= pool.max_workers.as_usize() {
    return Ok(TransitionOutcome::empty());
  }

  let mut victim_idx: usize = 0;
  let mut stolen_task_idx: Option<usize> = None;
  while victim_idx < pool.slots.len() {
    if victim_idx != thief_idx
      && let Some(idx) = pick_from_local_deque(pool, victim_idx)
    {
      stolen_task_idx = Some(idx);
      break;
    }
    victim_idx += 1;
  }

  let Some(task_idx) = stolen_task_idx else {
    return Ok(TransitionOutcome::empty());
  };
  assign_task_to_slot(pool, thief_idx, task_idx, next_epoch, now)
}

fn merge_outcomes(dst: &mut TransitionOutcome, src: TransitionOutcome) {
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

/// 一括割当の途中で `EpochOverflow` が起きて確定済み割当の副作用を失わないよう、実際に発生しうる割当数
/// （`Idle` ワーカー数・空き枠数・実行可能タスク数の最小値）分の世代番号を状態変更前に確保できるかを検証する。
fn ensure_epochs_for_batch(pool: &RepoPool, next_epoch: FencingEpoch) -> Result<(), DomainError> {
  let mut idle: usize = 0;
  let mut i: usize = 0;
  while i < pool.slots.len() {
    if pool.slots[i].state == WorkerSlotState::Idle {
      idle += 1;
    }
    i += 1;
  }
  let mut runnable: usize = 0;
  let mut t: usize = 0;
  while t < pool.tasks.len() {
    if pool.tasks[t].is_schedulable() {
      runnable += 1;
    }
    t += 1;
  }
  let max_workers = pool.max_workers.as_usize();
  let busy = pool.busy_count();
  let capacity = max_workers.saturating_sub(busy);
  let mut needed = if idle < capacity { idle } else { capacity };
  if runnable < needed {
    needed = runnable;
  }
  let mut probe = next_epoch;
  let mut k: usize = 0;
  while k < needed {
    probe = probe.checked_next()?;
    k += 1;
  }
  Ok(())
}

/// プール内の全 `Idle` ワーカーに対してスケジューリングおよびワークスティーリングを一括評価する。
pub fn schedule_and_steal(
  pool: &mut RepoPool,
  host_budget: &GlobalHostBudget,
  global_paused: bool,
  next_epoch: &mut FencingEpoch,
  now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError> {
  if global_paused || pool.paused || !host_budget.allows_dispatch() {
    return Ok(TransitionOutcome::empty());
  }
  ensure_epochs_for_batch(pool, *next_epoch)?;

  let mut total = TransitionOutcome::empty();
  let mut i: usize = 0;
  while i < pool.slots.len() {
    if pool.busy_count() >= pool.max_workers.as_usize() {
      break;
    }
    if pool.slots[i].state == WorkerSlotState::Idle {
      let worker_key = pool.slots[i].worker_key;
      let scheduled = schedule_next(pool, worker_key, host_budget, global_paused, next_epoch, now)?;
      let did_schedule = !scheduled.effects.is_empty();
      merge_outcomes(&mut total, scheduled);
      if !did_schedule && pool.busy_count() < pool.max_workers.as_usize() {
        let stolen = steal_task(pool, worker_key, host_budget, global_paused, next_epoch, now)?;
        merge_outcomes(&mut total, stolen);
      }
    }
    i += 1;
  }
  Ok(total)
}
