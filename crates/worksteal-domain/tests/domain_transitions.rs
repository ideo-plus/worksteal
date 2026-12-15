//! `worksteal-domain` の全状態遷移・不変条件・境界条件を検証する網羅テストスイート。

use worksteal_domain::{
  AttemptCount, AuthorityDecision, CompositeHeartbeatSignal, DomainEffect, DomainError, DomainEvent, DurationSecs,
  EjectionReason, EscalationReason, ExternalEscalationCause, FencingEpoch, GitHubObservation, GlobalHostBudget,
  HeartbeatPolicy, IssueNumber, MaxWorkers, ObservationSource, ObservedGitHubState, OrcaWorkerStatus, Permille,
  PrNumber, PriorityTier, RepoKey, RepoPool, RequestedAction, RestrictedAction, RetryLimit, RetryPolicy,
  SchedulerState, SlotLimit, TaskKey, TaskState, TimestampSecs, WorkerKey, WorkerSlotState, WorktreeHandoverDecision,
  WorktreePolicy, WorktreeState, all_issues_closed, apply_github_observation, apply_max_workers_reload,
  check_action_authority, check_restricted_action, complete_awaiting_task_manually, complete_escalated_task,
  decide_worktree_handover, enqueue_task, escalate_task, evaluate_heartbeat, exclude_task, filter_internal_blockers,
  has_common_issue, is_well_formed, link_pr_to_task, normalize_issue_list, on_merge_queue_ejected,
  on_merge_queue_entered, on_merge_queue_merged, pause_repo, promote_stale_prs, recover_escalated_task,
  reprioritize_task, resume_repo, schedule_and_steal, schedule_next, steal_task, tick_cooldown, unexclude_task,
  validate_max_workers_reload, verify_fencing, verify_fencing_and_complete, verify_fencing_and_update_status,
  verify_merged_issue_closures,
};

fn issue(n: u64) -> IssueNumber {
  IssueNumber::new(n).expect("valid issue")
}

fn pr(n: u64) -> PrNumber {
  PrNumber::new(n).expect("valid pr")
}

fn worker(n: u32) -> WorkerKey {
  WorkerKey::new(n).expect("valid worker")
}

fn repo(n: u32) -> RepoKey {
  RepoKey::new(n).expect("valid repo")
}

fn epoch(n: u64) -> FencingEpoch {
  FencingEpoch::new(n).expect("valid epoch")
}

fn ts(n: u64) -> TimestampSecs {
  TimestampSecs::new(n)
}

fn dur(n: u64) -> DurationSecs {
  DurationSecs::new(n)
}

fn default_retry_policy() -> RetryPolicy {
  RetryPolicy::new(RetryLimit::default_limit(), vec![dur(30), dur(120), dur(300)]).expect("valid retry policy")
}

fn healthy_budget() -> GlobalHostBudget {
  GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(200).expect("permille"),
    max_kern_num_files_permille: Permille::new(500).expect("permille"),
  }
}

fn assert_well_formed(pool: &RepoPool, next_epoch: FencingEpoch) {
  assert!(pool.slots.len() <= pool.max_workers.as_usize());
  assert!(pool.busy_count() <= pool.max_workers.as_usize());

  // Lean の `WellFormed`（`verification/lean-aeneas/WorkstealDomainProofs/Invariant/WellFormed.lean`）と同じ条件を検査する。
  for (i, s1) in pool.slots.iter().enumerate() {
    for (j, s2) in pool.slots.iter().enumerate() {
      if i != j {
        assert_ne!(s1.worker_key, s2.worker_key, "worker_keys_nodup");
      }
    }
    let leased = matches!(s1.state, WorkerSlotState::Busy | WorkerSlotState::Draining);
    if leased {
      assert!(s1.current_task.is_some(), "leased_has_task");
    }
    if let Some(k) = s1.current_task {
      assert!(leased, "slot_to_lease: current_task のスロットは稼働中");
      let owner = pool.tasks.iter().find(|t| t.key == k).expect("slot_to_lease: 担当タスクが存在する");
      let lease = owner.active_lease.expect("slot_to_lease: 担当タスクがリースを持つ");
      assert_eq!(lease.worker_key, s1.worker_key, "slot_to_lease: リースの持ち主");
    }
  }

  for (i, t1) in pool.tasks.iter().enumerate() {
    assert_eq!(t1.state == TaskState::Assigned, t1.active_lease.is_some());
    if t1.state == TaskState::Assigned {
      assert!(t1.blocked_by_issues.is_empty(), "assigned_unblocked");
    }
    assert_eq!(t1.linked_issues, normalize_issue_list(&t1.linked_issues));
    assert_eq!(t1.blocked_by_issues, normalize_issue_list(&t1.blocked_by_issues));
    assert!(!has_common_issue(&t1.linked_issues, &t1.blocked_by_issues));
    if let Some(lease) = t1.active_lease {
      assert_eq!(lease.task_key, t1.key, "lease_to_slot: リースの task_key");
      assert!(lease.epoch < next_epoch);
      let slot = pool.slots.iter().find(|s| s.worker_key == lease.worker_key).expect("slot exists");
      assert!(matches!(slot.state, WorkerSlotState::Busy | WorkerSlotState::Draining));
      assert_eq!(slot.current_task, Some(t1.key));
    }
    for (j, t2) in pool.tasks.iter().enumerate() {
      if i != j {
        assert_ne!(t1.key, t2.key);
        if t1.is_active() && t2.is_active() {
          assert!(!has_common_issue(&t1.linked_issues, &t2.linked_issues));
          if let (Some(p1), Some(p2)) = (t1.pr_number, t2.pr_number) {
            assert_ne!(p1, p2);
          }
        }
        if let (Some(l1), Some(l2)) = (t1.active_lease, t2.active_lease) {
          assert_ne!(l1.epoch, l2.epoch);
          assert_ne!(l1.worker_key, l2.worker_key);
        }
      }
    }
  }
}

#[test]
fn domain_primitives_enforce_bounds_and_ordering() {
  assert_eq!(IssueNumber::new(0), Err(DomainError::ZeroIdentifier));
  assert_eq!(PrNumber::new(0), Err(DomainError::ZeroIdentifier));
  assert_eq!(WorkerKey::new(0), Err(DomainError::ZeroIdentifier));
  assert_eq!(MaxWorkers::new(0), Err(DomainError::OutOfRange));
  assert_eq!(MaxWorkers::new(65), Err(DomainError::OutOfRange));
  let mw = MaxWorkers::new(4).expect("valid max workers");
  assert_eq!(SlotLimit::from_max_workers(mw).get(), 4);
  assert_eq!(SlotLimit::new(0), Err(DomainError::OutOfRange));
  assert_eq!(Permille::new(1001), Err(DomainError::OutOfRange));
  assert_eq!(Permille::new(500).expect("valid permille").get(), 500);
  assert_eq!(RetryLimit::new(0), Err(DomainError::OutOfRange));
  assert_eq!(RetryLimit::new(11), Err(DomainError::OutOfRange));
  assert_eq!(DurationSecs::new_positive(0), Err(DomainError::ZeroIdentifier));
  assert_eq!(ts(u64::MAX).checked_add(dur(1)), Err(DomainError::OutOfRange));
  assert_eq!(AttemptCount::new(u8::MAX).saturating_increment().get(), u8::MAX);

  // ULID 128-bit lexicographical comparison
  assert!(TaskKey::new(1, 999) < TaskKey::new(2, 0));
  assert!(TaskKey::new(2, 10) < TaskKey::new(2, 11));

  // RetryPolicy validation
  assert_eq!(RetryPolicy::new(RetryLimit::default_limit(), vec![]), Err(DomainError::InvalidRetryPolicy));
  assert_eq!(RetryPolicy::new(RetryLimit::default_limit(), vec![dur(30)]), Err(DomainError::InvalidRetryPolicy));
  assert_eq!(
    RetryPolicy::new(RetryLimit::default_limit(), vec![dur(120), dur(30)]),
    Err(DomainError::InvalidRetryPolicy)
  );
  assert_eq!(
    RetryPolicy::new(RetryLimit::default_limit(), vec![dur(0), dur(30)]),
    Err(DomainError::InvalidRetryPolicy)
  );

  // SchedulerState repo uniqueness
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(RepoPool::new(repo(1), mw)).expect("add repo 1");
  assert_eq!(sched.add_pool(RepoPool::new(repo(1), mw)), Err(DomainError::DuplicateRepoKey));
  assert_eq!(sched.find_pool_index(repo(1)), Some(0));
  sched.set_global_paused(true);
  assert!(sched.global_paused);
}

#[test]
fn issue_set_helpers_normalize_dedup_and_filter_internal_blockers() {
  let norm = normalize_issue_list(&[issue(102), issue(101), issue(102), issue(99)]);
  assert_eq!(norm, vec![issue(99), issue(101), issue(102)]);

  assert!(has_common_issue(&[issue(1), issue(5), issue(9)], &[issue(2), issue(5)]));
  assert!(!has_common_issue(&[issue(1), issue(3)], &[issue(2), issue(4)]));

  let ext = filter_internal_blockers(&[issue(101), issue(102)], &[issue(101), issue(200), issue(102), issue(200)]);
  assert_eq!(ext, vec![issue(200)]);

  assert!(all_issues_closed(&[], &[]));
  assert!(all_issues_closed(&[issue(101), issue(102)], &[issue(102), issue(101), issue(103)]));
  assert!(!all_issues_closed(&[issue(101), issue(102)], &[issue(101)]));
}

#[test]
fn enqueue_enforces_task_key_issue_and_pr_exclusivity_without_mutation() {
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  let k1 = TaskKey::new(1, 1);
  let k2 = TaskKey::new(1, 2);

  // Multi-issue task with self-dependency (101 blocked by 102 inside same task) -> Queued immediately
  let out = enqueue_task(
    &mut pool,
    k1,
    vec![issue(102), issue(101)],
    Some(issue(100)),
    vec![issue(102)],
    PriorityTier::BugFirst,
  )
  .expect("enqueue k1");
  assert_eq!(out.events, vec![DomainEvent::TaskEnqueued { task_key: k1, initial_state: TaskState::Queued }]);
  assert_eq!(pool.tasks[0].linked_issues, vec![issue(101), issue(102)]);
  assert!(pool.tasks[0].blocked_by_issues.is_empty());

  // Duplicate TaskKey rejected with zero state mutation
  let snap = pool.clone();
  assert_eq!(
    enqueue_task(&mut pool, k1, vec![issue(200)], None, vec![], PriorityTier::Normal),
    Err(DomainError::DuplicateTaskKey)
  );
  assert_eq!(pool, snap);

  // Overlapping active Issue rejected with zero state mutation
  assert_eq!(
    enqueue_task(&mut pool, k2, vec![issue(101), issue(201)], None, vec![], PriorityTier::Normal),
    Err(DomainError::IssueAlreadyOwned)
  );
  assert_eq!(pool, snap);

  // Non-overlapping task + PR uniqueness check
  enqueue_task(&mut pool, k2, vec![issue(201)], None, vec![issue(300)], PriorityTier::Normal).expect("enqueue k2");
  assert_eq!(pool.tasks[1].state, TaskState::Blocked);
  link_pr_to_task(&mut pool, k1, pr(50)).expect("link pr 50");
  let snap2 = pool.clone();
  assert_eq!(link_pr_to_task(&mut pool, k2, pr(50)), Err(DomainError::PrAlreadyLinked));
  assert_eq!(pool, snap2);

  assert_well_formed(&pool, epoch(1));
}

#[test]
fn scheduling_respects_priority_tiers_blocked_tasks_budget_pause_and_stealing() {
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");
  assert_eq!(pool.register_worker(worker(3)), Err(DomainError::WorkerCapacityExceeded));

  let k_blocked = TaskKey::new(1, 1);
  let k_normal = TaskKey::new(1, 2);
  let k_bug = TaskKey::new(1, 3);
  let k_local = TaskKey::new(1, 4);

  enqueue_task(&mut pool, k_blocked, vec![issue(1)], None, vec![issue(999)], PriorityTier::MergeQueueRecovery)
    .expect("blocked");
  enqueue_task(&mut pool, k_normal, vec![issue(2)], None, vec![], PriorityTier::Normal).expect("normal");
  enqueue_task(&mut pool, k_bug, vec![issue(3)], None, vec![], PriorityTier::BugFirst).expect("bug");
  enqueue_task(&mut pool, k_local, vec![issue(4)], None, vec![], PriorityTier::Normal).expect("local");

  // Put k_local on worker 1's LocalDeque and remove from global queue
  pool.global_queue.remove_key(k_local);
  pool.slots[0].local_deque.push_unique(k_local);

  let mut next_ep = epoch(1);

  // Host budget exceeded blocks all dispatch
  let mut full_budget = healthy_budget();
  full_budget.kern_num_files_ratio_permille = Permille::new(500).expect("permille");
  let out = schedule_and_steal(&mut pool, &full_budget, false, &mut next_ep, ts(100)).expect("blocked by budget");
  assert!(out.effects.is_empty());

  // Paused pool blocks all dispatch
  pause_repo(&mut pool);
  let out = schedule_and_steal(&mut pool, &healthy_budget(), false, &mut next_ep, ts(100)).expect("paused");
  assert!(out.effects.is_empty());
  resume_repo(&mut pool);

  // Worker 1 prefers its own LocalDeque when no MergeQueueRecovery exists
  let out1 = schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(100)).expect("w1");
  assert!(out1.events.contains(&DomainEvent::TaskAssigned {
    task_key: k_local,
    worker_key: worker(1),
    epoch: epoch(1),
  }));

  // Worker 2 picks BugFirst over Normal (and never picks Blocked)
  let out2 = schedule_next(&mut pool, worker(2), &healthy_budget(), false, &mut next_ep, ts(100)).expect("w2");
  assert!(out2.events.contains(&DomainEvent::TaskAssigned { task_key: k_bug, worker_key: worker(2), epoch: epoch(2) }));
  assert_eq!(pool.tasks[0].state, TaskState::Blocked);
  assert_well_formed(&pool, next_ep);

  // Steal from sibling LocalDeque when global queue is empty
  pool.global_queue.remove_key(k_normal);
  pool.slots[0].local_deque.push_unique(k_normal);
  verify_fencing_and_complete(&mut pool, k_bug, epoch(2), &[issue(3)], ts(110)).expect("complete k_bug");
  let stolen = steal_task(&mut pool, worker(2), &healthy_budget(), false, &mut next_ep, ts(120)).expect("steal");
  assert!(stolen.events.contains(&DomainEvent::TaskAssigned {
    task_key: k_normal,
    worker_key: worker(2),
    epoch: epoch(3),
  }));
  assert_well_formed(&pool, next_ep);
}

#[test]
fn merge_queue_release_ejection_poison_pill_and_issue_close_verification() {
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let retry = default_retry_policy();
  let mut next_ep = epoch(1);

  let k1 = TaskKey::new(2, 1);
  enqueue_task(&mut pool, k1, vec![issue(10), issue(11)], Some(issue(9)), vec![], PriorityTier::Normal).expect("enq");
  link_pr_to_task(&mut pool, k1, pr(77)).expect("link pr");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(100)).expect("assign");
  assert_eq!(pool.busy_count(), 1);

  // Entering Merge Queue releases worker lease immediately
  on_merge_queue_entered(&mut pool, pr(77), ts(120)).expect("mq enter");
  assert_eq!(pool.busy_count(), 0);
  assert_eq!(pool.slots[0].state, WorkerSlotState::Idle);
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
  assert_well_formed(&pool, next_ep);

  // 1st ejection -> Cooldown 30s, priority = MergeQueueRecovery
  on_merge_queue_ejected(&mut pool, pr(77), EjectionReason::CiFailed, &retry, ts(200)).expect("eject 1");
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  assert_eq!(pool.tasks[0].priority, PriorityTier::MergeQueueRecovery);
  assert_eq!(pool.tasks[0].retry.next_retry_at, Some(ts(230)));

  // Tick before cooldown -> still Cooldown; at 230 -> Queued
  tick_cooldown(&mut pool, ts(229));
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  tick_cooldown(&mut pool, ts(230));
  assert_eq!(pool.tasks[0].state, TaskState::Queued);

  // Re-enter MQ and eject 2nd time -> Cooldown 120s
  on_merge_queue_entered(&mut pool, pr(77), ts(240)).expect("mq enter 2");
  on_merge_queue_ejected(&mut pool, pr(77), EjectionReason::MergeConflict, &retry, ts(250)).expect("eject 2");
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  assert_eq!(pool.tasks[0].retry.next_retry_at, Some(ts(370)));

  // Re-enter MQ and eject 3rd time -> Escalated (poison pill limit = 3)
  tick_cooldown(&mut pool, ts(370));
  on_merge_queue_entered(&mut pool, pr(77), ts(380)).expect("mq enter 3");
  let esc_out = on_merge_queue_ejected(&mut pool, pr(77), EjectionReason::Timeout, &retry, ts(390)).expect("eject 3");
  assert_eq!(pool.tasks[0].state, TaskState::Escalated);
  assert!(esc_out.effects.contains(&DomainEffect::NotifyLieutenant {
    task_key: k1,
    pr_number: Some(pr(77)),
    reason: EscalationReason::PoisonPill { attempts: AttemptCount::new(3) },
    unclosed_issues: vec![],
  }));

  // Lieutenant recovers escalated task -> attempts reset to 0
  recover_escalated_task(&mut pool, k1).expect("recover");
  assert_eq!(pool.tasks[0].state, TaskState::Queued);
  assert_eq!(pool.tasks[0].retry.attempts, AttemptCount::zero());

  // Merge PR with only 1 of 2 linked issues closed -> AwaitingIssueClose
  on_merge_queue_entered(&mut pool, pr(77), ts(400)).expect("mq enter 4");
  on_merge_queue_merged(&mut pool, pr(77), &[issue(10)], ts(500)).expect("merged partial");
  assert_eq!(pool.tasks[0].state, TaskState::AwaitingIssueClose);

  // Before grace (120s) -> no notification
  let early = verify_merged_issue_closures(&mut pool, k1, &[issue(10)], dur(120), ts(619)).expect("early");
  assert!(early.effects.is_empty());

  // At grace (620s) -> single NotifyLieutenant with unclosed issue [11]
  let grace = verify_merged_issue_closures(&mut pool, k1, &[issue(10)], dur(120), ts(620)).expect("grace");
  assert_eq!(grace.effects.len(), 1);
  assert_eq!(
    grace.effects[0],
    DomainEffect::NotifyLieutenant {
      task_key: k1,
      pr_number: Some(pr(77)),
      reason: EscalationReason::UnclosedIssuesAfterMerge,
      unclosed_issues: vec![issue(11)],
    }
  );
  // Subsequent check does not duplicate notification
  let dup = verify_merged_issue_closures(&mut pool, k1, &[issue(10)], dur(120), ts(700)).expect("no dup");
  assert!(dup.effects.is_empty());

  // Manual completion transitions AwaitingIssueClose -> Completed
  complete_awaiting_task_manually(&mut pool, k1).expect("manual complete");
  assert_eq!(pool.tasks[0].state, TaskState::Completed);
  assert_well_formed(&pool, next_ep);
}

/// SC-009：Orca 状態が `Working` でも作業ツリー内プロセスが観測されなければ延長せず、最終活動時刻から 1000 秒
/// （900 + 120 以内）ではまだ失効しない。
#[test]
fn sc_009_working_without_worktree_process_neither_extends_nor_expires() {
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let hb = HeartbeatPolicy::default_policy();
  let retry = default_retry_policy();
  let mut next_ep = epoch(1);
  let k1 = TaskKey::new(3, 1);
  enqueue_task(&mut pool, k1, vec![issue(42)], None, vec![], PriorityTier::Normal).expect("enq");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(1000)).expect("assign");

  let out = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Working, has_worktree_process: false },
    &hb,
    &retry,
    ts(2000),
  )
  .expect("no extension");
  assert!(out.events.is_empty() && out.effects.is_empty());
  let lease = pool.tasks[0].active_lease.expect("lease kept");
  assert_eq!(lease.effective_activity_at, ts(1000), "the last activity time does not advance");
  assert_eq!(pool.slots[0].state, WorkerSlotState::Busy);
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn composite_heartbeat_and_fencing_reject_stale_epoch() {
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let hb = HeartbeatPolicy::default_policy();
  let retry = default_retry_policy();
  let mut next_ep = epoch(1);

  let k1 = TaskKey::new(3, 1);
  enqueue_task(&mut pool, k1, vec![issue(42)], None, vec![], PriorityTier::Normal).expect("enq");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(1000)).expect("assign");

  // Valid fencing updates activity; stale epoch rejected without mutating state
  verify_fencing(&pool, k1, epoch(1)).expect("valid epoch");
  let snap = pool.clone();
  assert_eq!(verify_fencing(&pool, k1, epoch(2)), Err(DomainError::StaleEpoch));
  assert_eq!(verify_fencing_and_update_status(&mut pool, k1, epoch(2), ts(1050)), Err(DomainError::StaleEpoch));
  assert_eq!(
    verify_fencing_and_complete(&mut pool, k1, epoch(2), &[issue(42)], ts(1050)),
    Err(DomainError::StaleEpoch)
  );
  assert_eq!(pool, snap);

  // Activity extension with worktree process advances effective_activity_at
  let ext = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Working, has_worktree_process: true },
    &hb,
    &retry,
    ts(1800),
  )
  .expect("extend");
  assert_eq!(
    ext.events,
    vec![DomainEvent::LeaseExtended { task_key: k1, worker_key: worker(1), effective_activity_at: ts(1800) }]
  );

  // Idle without a worktree process arms grace_deadline (+120s = 1920); the lease survives exactly at 1920 (Quint
  // `heartbeatExpireLease` uses a strict `>`), then faults at 1921
  let arm = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Idle, has_worktree_process: false },
    &hb,
    &retry,
    ts(1800),
  )
  .expect("arm grace");
  assert_eq!(
    arm.events,
    vec![DomainEvent::GraceDeadlineArmed { task_key: k1, worker_key: worker(1), deadline: ts(1920) }]
  );

  let at_deadline = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Idle, has_worktree_process: false },
    &hb,
    &retry,
    ts(1920),
  )
  .expect("grace boundary");
  assert!(at_deadline.events.is_empty() && at_deadline.effects.is_empty());
  assert_eq!(pool.slots[0].state, WorkerSlotState::Busy);
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);

  let fault = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Idle, has_worktree_process: false },
    &hb,
    &retry,
    ts(1921),
  )
  .expect("fault after grace");
  assert_eq!(pool.slots[0].state, WorkerSlotState::Faulted);
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  assert!(fault.effects.contains(&DomainEffect::InterruptWorker {
    worker_key: worker(1),
    task_key: k1,
    stale_epoch: epoch(1),
  }));

  // Fast-fail on QuotaPaused (429) immediately faults without waiting for inactivity timeout
  pool.recover_faulted_worker(worker(1)).expect("recover worker");
  tick_cooldown(&mut pool, ts(2000));
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(2000)).expect("reassign");
  let fast = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::QuotaPaused, has_worktree_process: true },
    &hb,
    &retry,
    ts(2001),
  )
  .expect("fast-fail");
  assert_eq!(pool.slots[0].state, WorkerSlotState::Faulted);
  assert!(fast.effects.contains(&DomainEffect::InterruptWorker {
    worker_key: worker(1),
    task_key: k1,
    stale_epoch: epoch(2),
  }));
  assert_well_formed(&pool, next_ep);
}

#[test]
fn worktree_handover_restricted_actions_exclusion_stale_pr_and_reload() {
  // Worktree handover 4 variants
  assert_eq!(
    decide_worktree_handover(WorktreeState::HasExistingPr { pr_number: pr(9) }, WorktreePolicy::EscalateOnly, false),
    WorktreeHandoverDecision::NewChildWorktreeFromPr { pr_number: pr(9) }
  );
  assert_eq!(
    decide_worktree_handover(WorktreeState::NoPrWithPushedBranch, WorktreePolicy::EscalateOnly, false),
    WorktreeHandoverDecision::NewChildWorktreeFromPushedBranch
  );
  assert_eq!(
    decide_worktree_handover(WorktreeState::NoPrWithUnpushedLocalDiff, WorktreePolicy::HandoverOrEscalate, true),
    WorktreeHandoverDecision::HandoverExistingWorktree
  );
  assert_eq!(
    decide_worktree_handover(WorktreeState::NoPrWithUnpushedLocalDiff, WorktreePolicy::HandoverOrEscalate, false),
    WorktreeHandoverDecision::EscalatePreservingDiff
  );
  assert_eq!(
    decide_worktree_handover(WorktreeState::NoPrWithUnpushedLocalDiff, WorktreePolicy::EscalateOnly, true),
    WorktreeHandoverDecision::EscalatePreservingDiff
  );
  assert_eq!(
    decide_worktree_handover(WorktreeState::NoPrClean, WorktreePolicy::EscalateOnly, false),
    WorktreeHandoverDecision::NewChildWorktreeFromBase
  );

  // Restricted actions 5 domains unconditionally escalate
  assert_eq!(check_action_authority(RequestedAction::SpawnOrResumeWorker), AuthorityDecision::Permitted);
  assert_eq!(check_action_authority(RequestedAction::NormalBranchWork), AuthorityDecision::Permitted);
  assert_eq!(check_action_authority(RequestedAction::NormalPrUpdate), AuthorityDecision::Permitted);
  assert_eq!(check_action_authority(RequestedAction::RequeueTask), AuthorityDecision::Permitted);
  for restricted in [
    RestrictedAction::ForcePush,
    RestrictedAction::BranchProtectionChange,
    RestrictedAction::DesignApproval,
    RestrictedAction::CiWorkflowChangeApproval,
    RestrictedAction::ExternalRepoOperation,
  ] {
    assert_eq!(
      check_action_authority(RequestedAction::Restricted(restricted)),
      AuthorityDecision::Escalate(restricted)
    );
    assert_eq!(check_restricted_action(restricted), AuthorityDecision::Escalate(restricted));
  }

  // Exclusion preserves primary state; reprioritize & stale PR promotion; reload shrink check
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(3).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");
  pool.register_worker(worker(3)).expect("w3");

  let k1 = TaskKey::new(4, 1);
  let k2 = TaskKey::new(4, 2);
  let retry = default_retry_policy();
  apply_github_observation(
    &mut pool,
    k1,
    GitHubObservation {
      source: ObservationSource::Webhook,
      task_key: None,
      linked_issues: vec![issue(501)],
      parent_issue: None,
      base_priority: Some(PriorityTier::Normal),
      blocked_by_issues: vec![],
      closed_issues: vec![],
      pr_number: Some(pr(501)),
      fetch_started_at: ts(1000),
      github_updated_at: ts(1000),
      delivery_id_hash: Some(12345),
      observed_state: ObservedGitHubState::Open,
    },
    &retry,
    dur(120),
    ts(1000),
  )
  .expect("webhook obs");

  // Stale GraphQL poll (fetch_started_at < last_webhook_observed_at) is ignored harmlessly
  let stale_obs = apply_github_observation(
    &mut pool,
    k2,
    GitHubObservation {
      source: ObservationSource::GraphQlPoll,
      task_key: Some(k1),
      linked_issues: vec![issue(501)],
      parent_issue: None,
      base_priority: Some(PriorityTier::BugFirst),
      blocked_by_issues: vec![issue(999)],
      closed_issues: vec![],
      pr_number: Some(pr(501)),
      fetch_started_at: ts(900),
      github_updated_at: ts(1100),
      delivery_id_hash: None,
      observed_state: ObservedGitHubState::Open,
    },
    &retry,
    dur(120),
    ts(1100),
  )
  .expect("stale poll ignored");
  assert_eq!(stale_obs.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k1) }]);
  assert_eq!(pool.tasks[0].state, TaskState::Queued);

  // Stale PR promotion after 3600s
  promote_stale_prs(&mut pool, dur(3600), ts(4601));
  assert_eq!(pool.tasks[0].priority, PriorityTier::StalePrRecovery);
  reprioritize_task(&mut pool, k1, PriorityTier::Normal).expect("override");
  assert_eq!(pool.tasks[0].effective_priority(), PriorityTier::StalePrRecovery);

  // Exclude / unexclude preserves state
  exclude_task(&mut pool, k1, false).expect("exclude local");
  assert!(pool.tasks[0].is_excluded());
  assert_eq!(pool.tasks[0].state, TaskState::Queued);
  unexclude_task(&mut pool, k1, false).expect("unexclude local");
  assert!(!pool.tasks[0].is_excluded());

  // Reload shrink below busy count rejected; safe shrink succeeds
  let mut next_ep = epoch(1);
  enqueue_task(&mut pool, k2, vec![issue(502)], None, vec![], PriorityTier::Normal).expect("enq k2");
  schedule_and_steal(&mut pool, &healthy_budget(), false, &mut next_ep, ts(5000)).expect("assign 2");
  assert_eq!(pool.busy_count(), 2);
  assert_eq!(
    validate_max_workers_reload(&pool, MaxWorkers::new(1).expect("1")),
    Err(DomainError::MaxWorkersShrinkBelowBusy)
  );
  apply_max_workers_reload(&mut pool, MaxWorkers::new(2).expect("2")).expect("shrink to 2 ok");
  assert_eq!(pool.max_workers.get(), 2);
  assert_eq!(pool.slots.len(), 2);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn rev14_002_reload_shrink_spills_dropped_slot_local_deque_to_global_queue() {
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");

  let k1 = TaskKey::new(10, 1);
  let k_local = TaskKey::new(10, 2);
  enqueue_task(&mut pool, k1, vec![issue(601)], None, vec![], PriorityTier::Normal).expect("enq k1");
  enqueue_task(&mut pool, k_local, vec![issue(602)], None, vec![], PriorityTier::Normal).expect("enq k_local");

  // Assign k1 to worker 1, put k_local on worker 2's LocalDeque via enqueue_local_task
  let mut next_ep = epoch(1);
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(100)).expect("assign w1");
  pool.enqueue_local_task(worker(2), k_local).expect("enqueue local on w2");
  assert_eq!(pool.slots[1].local_deque.len(), 1);
  assert!(pool.global_queue.is_empty());

  // Shrink max_workers from 2 to 1: worker 2 is dropped and k_local must spill to global_queue
  apply_max_workers_reload(&mut pool, MaxWorkers::new(1).expect("1")).expect("shrink to 1");
  assert_eq!(pool.slots.len(), 1);
  assert_eq!(pool.global_queue.entries, vec![k_local]);

  // Complete k1 on worker 1, then worker 1 picks up spilled k_local
  verify_fencing_and_complete(&mut pool, k1, epoch(1), &[issue(601)], ts(200)).expect("complete k1");
  let next_out = schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(210)).expect("sched");
  assert!(next_out.events.contains(&DomainEvent::TaskAssigned {
    task_key: k_local,
    worker_key: worker(1),
    epoch: epoch(2),
  }));
  assert_well_formed(&pool, next_ep);
}

#[test]
fn rev14_003_observation_protects_assigned_and_completed_tasks() {
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let retry = default_retry_policy();
  let mut next_ep = epoch(1);

  let k1 = TaskKey::new(11, 1);
  enqueue_task(&mut pool, k1, vec![issue(701)], None, vec![], PriorityTier::Normal).expect("enq");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(100)).expect("assign");
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);

  // Retroactive blocker observation while Assigned must NOT corrupt blocked_by_issues
  apply_github_observation(
    &mut pool,
    TaskKey::new(11, 2),
    GitHubObservation {
      source: ObservationSource::Webhook,
      task_key: Some(k1),
      linked_issues: vec![issue(701)],
      parent_issue: None,
      base_priority: None,
      blocked_by_issues: vec![issue(999)],
      closed_issues: vec![],
      pr_number: Some(pr(701)),
      fetch_started_at: ts(110),
      github_updated_at: ts(110),
      delivery_id_hash: None,
      observed_state: ObservedGitHubState::Open,
    },
    &retry,
    dur(120),
    ts(110),
  )
  .expect("obs while assigned");
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);
  assert!(pool.tasks[0].blocked_by_issues.is_empty());

  // Complete task, then later observation must be ignored without mutating Completed task
  verify_fencing_and_complete(&mut pool, k1, epoch(1), &[issue(701)], ts(150)).expect("complete");
  let snap = pool.tasks[0].clone();
  let ign = apply_github_observation(
    &mut pool,
    TaskKey::new(11, 3),
    GitHubObservation {
      source: ObservationSource::Webhook,
      task_key: Some(k1),
      linked_issues: vec![issue(701), issue(702)],
      parent_issue: Some(issue(700)),
      base_priority: Some(PriorityTier::BugFirst),
      blocked_by_issues: vec![issue(999)],
      closed_issues: vec![],
      pr_number: Some(pr(799)),
      fetch_started_at: ts(200),
      github_updated_at: ts(200),
      delivery_id_hash: None,
      observed_state: ObservedGitHubState::Open,
    },
    &retry,
    dur(120),
    ts(200),
  )
  .expect("ignored after completed");
  assert_eq!(ign.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k1) }]);
  assert_eq!(pool.tasks[0], snap);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn rev14_005_boundary_inactivity_errored_dynamic_block_reuse_priority_monotonic_and_overflow() {
  let retry = default_retry_policy();
  let mut hb = HeartbeatPolicy::default_policy();

  // 1. Inactivity boundary: elapsed == 1020s survives, 1021s faults; plus Errored fast-fail; plus REV14-006 extend flag
  let mut pool = RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");
  let mut next_ep = epoch(1);
  let k1 = TaskKey::new(12, 1);
  let k2 = TaskKey::new(12, 2);
  enqueue_task(&mut pool, k1, vec![issue(801)], None, vec![], PriorityTier::Normal).expect("enq k1");
  enqueue_task(&mut pool, k2, vec![issue(802)], None, vec![], PriorityTier::Normal).expect("enq k2");
  schedule_and_steal(&mut pool, &healthy_budget(), false, &mut next_ep, ts(1000)).expect("assign 2");

  // Disable extend_on_worktree_process to verify REV14-006 respects policy flags
  hb.extend_on_worktree_process = false;
  let survive = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Working, has_worktree_process: true },
    &hb,
    &retry,
    ts(2020),
  )
  .expect("1020s survives");
  assert!(survive.events.is_empty());
  assert_eq!(pool.slots[0].state, WorkerSlotState::Busy);

  let fault = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Working, has_worktree_process: true },
    &hb,
    &retry,
    ts(2021),
  )
  .expect("1021s faults when extend flag disabled");
  assert_eq!(pool.slots[0].state, WorkerSlotState::Faulted);
  assert!(!fault.effects.is_empty());

  // OrcaWorkerStatus::Errored fast-fails immediately
  let err_fault = evaluate_heartbeat(
    &mut pool,
    worker(2),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Errored, has_worktree_process: true },
    &hb,
    &retry,
    ts(1001),
  )
  .expect("errored fast-fail");
  assert_eq!(pool.slots[1].state, WorkerSlotState::Faulted);
  assert!(!err_fault.effects.is_empty());

  // 2. Dynamic Queued -> Blocked -> Queued via apply_github_observation
  let mut pool2 = RepoPool::new(repo(2), MaxWorkers::new(2).expect("mw"));
  pool2.register_worker(worker(1)).expect("w1");
  let kb = TaskKey::new(13, 1);
  enqueue_task(&mut pool2, kb, vec![issue(901)], None, vec![], PriorityTier::Normal).expect("enq kb");
  assert_eq!(pool2.tasks[0].state, TaskState::Queued);

  apply_github_observation(
    &mut pool2,
    TaskKey::new(13, 2),
    GitHubObservation {
      source: ObservationSource::GraphQlPoll,
      task_key: Some(kb),
      linked_issues: vec![issue(901)],
      parent_issue: None,
      base_priority: None,
      blocked_by_issues: vec![issue(950)],
      closed_issues: vec![],
      pr_number: None,
      fetch_started_at: ts(100),
      github_updated_at: ts(100),
      delivery_id_hash: None,
      observed_state: ObservedGitHubState::Open,
    },
    &retry,
    dur(120),
    ts(100),
  )
  .expect("queued -> blocked");
  assert_eq!(pool2.tasks[0].state, TaskState::Blocked);

  apply_github_observation(
    &mut pool2,
    TaskKey::new(13, 3),
    GitHubObservation {
      source: ObservationSource::GraphQlPoll,
      task_key: Some(kb),
      linked_issues: vec![issue(901)],
      parent_issue: None,
      base_priority: None,
      blocked_by_issues: vec![],
      closed_issues: vec![],
      pr_number: Some(pr(901)),
      fetch_started_at: ts(110),
      github_updated_at: ts(110),
      delivery_id_hash: None,
      observed_state: ObservedGitHubState::Open,
    },
    &retry,
    dur(120),
    ts(110),
  )
  .expect("blocked -> queued");
  assert_eq!(pool2.tasks[0].state, TaskState::Queued);

  // 5. Same-second collision monotonic rank: InMergeQueue ignores backward Open at same github_updated_at
  apply_github_observation(
    &mut pool2,
    TaskKey::new(13, 4),
    GitHubObservation {
      source: ObservationSource::Webhook,
      task_key: Some(kb),
      linked_issues: vec![issue(901)],
      parent_issue: None,
      base_priority: None,
      blocked_by_issues: vec![],
      closed_issues: vec![],
      pr_number: Some(pr(901)),
      fetch_started_at: ts(120),
      github_updated_at: ts(120),
      delivery_id_hash: None,
      observed_state: ObservedGitHubState::InMergeQueue,
    },
    &retry,
    dur(120),
    ts(120),
  )
  .expect("enter mq");
  assert_eq!(pool2.tasks[0].state, TaskState::InMergeQueue);

  let backward = apply_github_observation(
    &mut pool2,
    TaskKey::new(13, 5),
    GitHubObservation {
      source: ObservationSource::Webhook,
      task_key: Some(kb),
      linked_issues: vec![issue(901)],
      parent_issue: None,
      base_priority: None,
      blocked_by_issues: vec![],
      closed_issues: vec![],
      pr_number: Some(pr(901)),
      fetch_started_at: ts(120),
      github_updated_at: ts(120),
      delivery_id_hash: None,
      observed_state: ObservedGitHubState::Open,
    },
    &retry,
    dur(120),
    ts(120),
  )
  .expect("backward ignored");
  assert_eq!(backward.events, vec![DomainEvent::ObservationIgnored { task_key: Some(kb) }]);
  assert_eq!(pool2.tasks[0].state, TaskState::InMergeQueue);

  // 3. After Completed, same IssueNumber and PrNumber can be reassigned to a new task
  on_merge_queue_merged(&mut pool2, pr(901), &[issue(901)], ts(130)).expect("merge complete");
  assert_eq!(pool2.tasks[0].state, TaskState::Completed);
  let kb_new = TaskKey::new(13, 6);
  enqueue_task(&mut pool2, kb_new, vec![issue(901)], None, vec![], PriorityTier::Normal).expect("reuse issue");
  link_pr_to_task(&mut pool2, kb_new, pr(901)).expect("reuse pr");

  // 4. GlobalPriorityQueue MergeQueueRecovery preempts worker's own LocalDeque
  let mut pool3 = RepoPool::new(repo(3), MaxWorkers::new(2).expect("mw"));
  pool3.register_worker(worker(1)).expect("w1");
  let k_loc = TaskKey::new(14, 1);
  let k_mqr = TaskKey::new(14, 2);
  enqueue_task(&mut pool3, k_loc, vec![issue(1001)], None, vec![], PriorityTier::BugFirst).expect("enq loc");
  enqueue_task(&mut pool3, k_mqr, vec![issue(1002)], None, vec![], PriorityTier::MergeQueueRecovery).expect("enq mqr");
  pool3.enqueue_local_task(worker(1), k_loc).expect("local enqueue");
  let mut ep3 = epoch(1);
  let picked = schedule_next(&mut pool3, worker(1), &healthy_budget(), false, &mut ep3, ts(500)).expect("pick mqr");
  assert!(picked.events.contains(&DomainEvent::TaskAssigned {
    task_key: k_mqr,
    worker_key: worker(1),
    epoch: epoch(1),
  }));

  // 6. Epoch overflow leaves state unchanged; TimestampSecs::MAX saturates in verify_merged_issue_closures
  let mut max_ep = epoch(u64::MAX);
  let mut pool4 = RepoPool::new(repo(4), MaxWorkers::new(1).expect("mw"));
  pool4.register_worker(worker(1)).expect("w1");
  let ko = TaskKey::new(15, 1);
  enqueue_task(&mut pool4, ko, vec![issue(1101)], None, vec![], PriorityTier::Normal).expect("enq ko");
  let snap4 = pool4.clone();
  assert_eq!(
    schedule_next(&mut pool4, worker(1), &healthy_budget(), false, &mut max_ep, ts(100)),
    Err(DomainError::EpochOverflow)
  );
  assert_eq!(pool4, snap4);

  link_pr_to_task(&mut pool4, ko, pr(1101)).expect("link pr");
  on_merge_queue_entered(&mut pool4, pr(1101), ts(u64::MAX)).expect("enter mq");
  on_merge_queue_merged(&mut pool4, pr(1101), &[], ts(u64::MAX)).expect("merged at u64::MAX");
  let sat_out = verify_merged_issue_closures(&mut pool4, ko, &[], dur(120), ts(u64::MAX)).expect("saturated grace");
  assert_eq!(sat_out.effects.len(), 1);
}

#[test]
fn rev14_007_enqueue_local_task_rejects_invalid_and_cross_slot_duplicates() {
  let mut pool = RepoPool::new(repo(5), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");

  let k_queued = TaskKey::new(16, 1);
  let k_blocked = TaskKey::new(16, 2);
  enqueue_task(&mut pool, k_queued, vec![issue(1201)], None, vec![], PriorityTier::Normal).expect("enq q");
  enqueue_task(&mut pool, k_blocked, vec![issue(1202)], None, vec![issue(9999)], PriorityTier::Normal).expect("enq b");

  assert_eq!(pool.enqueue_local_task(worker(99), k_queued), Err(DomainError::WorkerNotFound));
  assert_eq!(pool.enqueue_local_task(worker(1), TaskKey::new(99, 99)), Err(DomainError::TaskNotFound));
  // 依存未解決の追撃タスクは `Blocked` のまま LocalDeque に在籍できるが、`Queued` になるまで割り当てられない。
  pool.enqueue_local_task(worker(1), k_blocked).expect("blocked follow-up waits locally");

  pool.enqueue_local_task(worker(1), k_queued).expect("ok on w1");
  assert_eq!(pool.enqueue_local_task(worker(2), k_queued), Err(DomainError::DuplicateTaskKey));

  pool.slots[1].state = WorkerSlotState::Faulted;
  let k_queued2 = TaskKey::new(16, 3);
  enqueue_task(&mut pool, k_queued2, vec![issue(1203)], None, vec![], PriorityTier::Normal).expect("enq q2");
  assert_eq!(pool.enqueue_local_task(worker(2), k_queued2), Err(DomainError::InvalidStateTransition));
}

fn observation(
  task_key: Option<TaskKey>,
  linked: Vec<IssueNumber>,
  blocked: Vec<IssueNumber>,
  pr_number: Option<PrNumber>,
  at: u64,
  observed_state: ObservedGitHubState,
) -> GitHubObservation {
  GitHubObservation {
    source: ObservationSource::Webhook,
    task_key,
    linked_issues: linked,
    parent_issue: None,
    base_priority: None,
    blocked_by_issues: blocked,
    closed_issues: vec![],
    pr_number,
    fetch_started_at: ts(at),
    github_updated_at: ts(at),
    delivery_id_hash: None,
    observed_state,
  }
}

fn single_worker_pool_with_pr_task(k: TaskKey, issue_no: u64, pr_no: u64) -> (RepoPool, FencingEpoch) {
  let mut pool = RepoPool::new(repo(7), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let mut next_ep = epoch(1);
  enqueue_task(&mut pool, k, vec![issue(issue_no)], None, vec![], PriorityTier::Normal).expect("enq");
  link_pr_to_task(&mut pool, k, pr(pr_no)).expect("link");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(10)).expect("assign");
  (pool, next_ep)
}

#[test]
fn coderabbit_replayed_ejection_after_direct_reentry_is_ignored() {
  let k = TaskKey::new(30, 1);
  let (mut pool, next_ep) = single_worker_pool_with_pr_task(k, 3001, 3001);
  let retry = RetryPolicy::new(RetryLimit::new(2).expect("limit"), vec![dur(30)]).expect("policy");
  on_merge_queue_entered(&mut pool, pr(3001), ts(50)).expect("enter");

  let ejected =
    observation(Some(k), vec![], vec![], Some(pr(3001)), 100, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  apply_github_observation(&mut pool, TaskKey::new(30, 9), ejected.clone(), &retry, dur(120), ts(100)).expect("eject");
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  assert_eq!(pool.tasks[0].retry.attempts.get(), 1);

  tick_cooldown(&mut pool, ts(200));
  on_merge_queue_entered(&mut pool, pr(3001), ts(200)).expect("re-enter");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);

  let replay =
    apply_github_observation(&mut pool, TaskKey::new(30, 9), ejected, &retry, dur(120), ts(300)).expect("replay");
  assert_eq!(replay.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
  assert_eq!(pool.tasks[0].retry.attempts.get(), 1);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn coderabbit_same_second_queue_entry_replay_after_ejection_keeps_replacement_lease() {
  let k = TaskKey::new(31, 1);
  let (mut pool, mut next_ep) = single_worker_pool_with_pr_task(k, 3101, 3101);
  let retry = default_retry_policy();
  let in_mq = observation(Some(k), vec![], vec![], Some(pr(3101)), 100, ObservedGitHubState::InMergeQueue);
  let ejected =
    observation(Some(k), vec![], vec![], Some(pr(3101)), 100, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  apply_github_observation(&mut pool, TaskKey::new(31, 9), in_mq.clone(), &retry, dur(120), ts(100)).expect("in mq");
  apply_github_observation(&mut pool, TaskKey::new(31, 9), ejected.clone(), &retry, dur(120), ts(100)).expect("eject");
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);

  tick_cooldown(&mut pool, ts(1000));
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(1000)).expect("reassign");
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);
  let lease = pool.tasks[0].active_lease;

  for obs in [in_mq, ejected] {
    let out =
      apply_github_observation(&mut pool, TaskKey::new(31, 9), obs, &retry, dur(120), ts(1100)).expect("replay");
    assert_eq!(out.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  }
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);
  assert_eq!(pool.tasks[0].active_lease, lease);
  assert_eq!(pool.tasks[0].retry.attempts.get(), 1);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn coderabbit_ejection_snapshot_blockers_survive_cooldown() {
  let k = TaskKey::new(32, 1);
  let (mut pool, mut next_ep) = single_worker_pool_with_pr_task(k, 3201, 3201);
  let retry = default_retry_policy();
  on_merge_queue_entered(&mut pool, pr(3201), ts(50)).expect("enter");
  let ejected = observation(
    Some(k),
    vec![],
    vec![issue(9901)],
    Some(pr(3201)),
    100,
    ObservedGitHubState::Ejected(EjectionReason::MergeConflict),
  );
  apply_github_observation(&mut pool, TaskKey::new(32, 9), ejected, &retry, dur(120), ts(100)).expect("eject");
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  assert_eq!(pool.tasks[0].blocked_by_issues, vec![issue(9901)]);

  tick_cooldown(&mut pool, ts(1000));
  assert_eq!(pool.tasks[0].state, TaskState::Blocked);
  let out = schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(1000)).expect("schedule");
  assert!(out.effects.is_empty());
  assert_well_formed(&pool, next_ep);
}

#[test]
fn coderabbit_local_deque_keeps_blocked_follow_up_and_rejects_merge_queue_recovery() {
  let mut pool = RepoPool::new(repo(8), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");
  let retry = default_retry_policy();

  let k_follow = TaskKey::new(33, 1);
  enqueue_task(&mut pool, k_follow, vec![issue(3301)], None, vec![issue(9902)], PriorityTier::Normal).expect("enq");
  pool.enqueue_local_task(worker(1), k_follow).expect("blocked follow-up placed locally");
  let unblock = observation(Some(k_follow), vec![], vec![], None, 100, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(33, 9), unblock, &retry, dur(120), ts(100)).expect("unblock");
  assert_eq!(pool.tasks[0].state, TaskState::Queued);
  assert!(!pool.global_queue.entries.contains(&k_follow));
  assert_eq!(pool.slots[0].local_deque.entries, vec![k_follow]);

  let k_mqr = TaskKey::new(33, 2);
  enqueue_task(&mut pool, k_mqr, vec![issue(3302)], None, vec![], PriorityTier::Normal).expect("enq mqr");
  link_pr_to_task(&mut pool, k_mqr, pr(3302)).expect("link");
  on_merge_queue_entered(&mut pool, pr(3302), ts(100)).expect("enter");
  on_merge_queue_ejected(&mut pool, pr(3302), EjectionReason::CiFailed, &retry, ts(100)).expect("eject");
  tick_cooldown(&mut pool, ts(1000));
  assert_eq!(pool.tasks[1].effective_priority(), PriorityTier::MergeQueueRecovery);
  assert_eq!(pool.enqueue_local_task(worker(2), k_mqr), Err(DomainError::InvalidStateTransition));
  assert!(pool.global_queue.entries.contains(&k_mqr));
}

#[test]
fn coderabbit_relinking_pr_drops_previous_pr_observation_metadata() {
  let mut pool = RepoPool::new(repo(9), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(34, 1);
  enqueue_task(&mut pool, k, vec![issue(3401)], None, vec![], PriorityTier::Normal).expect("enq");
  let first = observation(Some(k), vec![], vec![], Some(pr(3401)), 200, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(34, 9), first, &retry, dur(120), ts(200)).expect("pr1");
  assert_eq!(pool.tasks[0].pr_updated_at, Some(ts(200)));

  link_pr_to_task(&mut pool, k, pr(3401)).expect("same pr relink");
  assert_eq!(pool.tasks[0].last_github_updated_at, Some(ts(200)));

  link_pr_to_task(&mut pool, k, pr(3402)).expect("replace pr");
  assert_eq!(pool.tasks[0].pr_updated_at, None);
  assert_eq!(pool.tasks[0].last_github_updated_at, None);
  let stale_out = promote_stale_prs(&mut pool, dur(3600), ts(3701));
  assert!(stale_out.events.is_empty());

  let second = observation(Some(k), vec![], vec![], Some(pr(3402)), 100, ObservedGitHubState::Open);
  let out = apply_github_observation(&mut pool, TaskKey::new(34, 9), second, &retry, dur(120), ts(300)).expect("pr2");
  assert!(!out.events.contains(&DomainEvent::ObservationIgnored { task_key: Some(k) }));
  assert_eq!(pool.tasks[0].pr_updated_at, Some(ts(100)));
}

#[test]
fn coderabbit_task_new_normalizes_issue_sets_before_initial_state() {
  let task = worksteal_domain::Task::new(
    TaskKey::new(35, 1),
    &[issue(9), issue(1), issue(9)],
    None,
    &[issue(1), issue(50), issue(20)],
    PriorityTier::Normal,
  );
  assert_eq!(task.linked_issues, vec![issue(1), issue(9)]);
  assert_eq!(task.blocked_by_issues, vec![issue(20), issue(50)]);
  assert_eq!(task.state, TaskState::Blocked);

  let internal_only =
    worksteal_domain::Task::new(TaskKey::new(35, 2), &[issue(1)], None, &[issue(1)], PriorityTier::Normal);
  assert!(internal_only.blocked_by_issues.is_empty());
  assert_eq!(internal_only.state, TaskState::Queued);
}

#[test]
fn coderabbit_inactivity_expiry_precedes_idle_grace() {
  let mut pool = RepoPool::new(repo(10), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let retry = default_retry_policy();
  let hb = HeartbeatPolicy::default_policy();
  let mut next_ep = epoch(1);
  let k = TaskKey::new(36, 1);
  enqueue_task(&mut pool, k, vec![issue(3601)], None, vec![], PriorityTier::Normal).expect("enq");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(1000)).expect("assign");

  let idle = CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Idle, has_worktree_process: false };
  let out = evaluate_heartbeat(&mut pool, worker(1), idle, &hb, &retry, ts(2021)).expect("hb");
  assert!(out.events.contains(&DomainEvent::WorkerFaulted { worker_key: worker(1), task_key: k }));
  assert_eq!(pool.slots[0].state, WorkerSlotState::Faulted);
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
}

#[test]
fn coderabbit_batch_epoch_overflow_rejects_before_committing_any_assignment() {
  let mut pool = RepoPool::new(repo(11), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");
  enqueue_task(&mut pool, TaskKey::new(37, 1), vec![issue(3701)], None, vec![], PriorityTier::Normal).expect("enq1");
  enqueue_task(&mut pool, TaskKey::new(37, 2), vec![issue(3702)], None, vec![], PriorityTier::Normal).expect("enq2");
  let snap = pool.clone();
  let mut next_ep = epoch(u64::MAX - 1);
  assert_eq!(
    schedule_and_steal(&mut pool, &healthy_budget(), false, &mut next_ep, ts(100)),
    Err(DomainError::EpochOverflow)
  );
  assert_eq!(pool, snap);
  assert_eq!(next_ep, epoch(u64::MAX - 1));
}

#[test]
fn coderabbit_add_pool_rejects_leases_not_below_next_epoch() {
  let mut pool = RepoPool::new(repo(12), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let mut issued = epoch(5);
  enqueue_task(&mut pool, TaskKey::new(38, 1), vec![issue(3801)], None, vec![], PriorityTier::Normal).expect("enq");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut issued, ts(10)).expect("assign epoch 5");

  let mut behind = SchedulerState::new(healthy_budget(), epoch(5));
  assert_eq!(behind.add_pool(pool.clone()), Err(DomainError::StaleEpoch));
  assert!(behind.pools.is_empty());

  let mut restored = SchedulerState::new(healthy_budget(), issued);
  restored.add_pool(pool).expect("restored high-water mark admits pool");
}

fn pool_with_worker(r: u32, w: u32) -> RepoPool {
  let mut pool = RepoPool::new(repo(r), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(w)).expect("register");
  pool
}

#[test]
fn add_pool_rejects_worker_key_registered_in_another_pool() {
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(pool_with_worker(1, 7)).expect("add repo 1");
  assert_eq!(sched.add_pool(pool_with_worker(2, 7)), Err(DomainError::DuplicateWorkerKey));
  assert_eq!(sched.pools.len(), 1);
  sched.add_pool(pool_with_worker(2, 8)).expect("distinct worker admits pool");
  assert_eq!(sched.pools.len(), 2);
}

#[test]
fn add_pool_checks_repo_key_before_worker_key() {
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(pool_with_worker(1, 7)).expect("add repo 1");
  assert_eq!(sched.add_pool(pool_with_worker(1, 7)), Err(DomainError::DuplicateRepoKey));
}

#[test]
fn scheduler_register_worker_rejects_cross_pool_duplicate() {
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(RepoPool::new(repo(1), MaxWorkers::new(2).expect("mw"))).expect("add repo 1");
  sched.add_pool(RepoPool::new(repo(2), MaxWorkers::new(2).expect("mw"))).expect("add repo 2");
  sched.register_worker(repo(1), worker(7)).expect("register in repo 1");
  let snap = sched.clone();
  assert_eq!(sched.register_worker(repo(2), worker(7)), Err(DomainError::DuplicateWorkerKey));
  assert_eq!(sched.register_worker(repo(1), worker(7)), Err(DomainError::DuplicateWorkerKey));
  assert_eq!(sched, snap);
  sched.register_worker(repo(2), worker(8)).expect("register in repo 2");
  assert_eq!(sched.pools[1].slots.len(), 1);
  assert_eq!(sched.pools[1].slots[0].worker_key, worker(8));
}

#[test]
fn scheduler_register_worker_rejects_unknown_repo() {
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(pool_with_worker(1, 7)).expect("add repo 1");
  let snap = sched.clone();
  assert_eq!(sched.register_worker(repo(9), worker(7)), Err(DomainError::RepoNotFound));
  assert_eq!(sched.register_worker(repo(9), worker(8)), Err(DomainError::RepoNotFound));
  assert_eq!(sched, snap);
}

#[test]
fn scheduler_register_worker_keeps_pool_capacity_check() {
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(RepoPool::new(repo(1), MaxWorkers::new(1).expect("mw"))).expect("add repo 1");
  sched.register_worker(repo(1), worker(1)).expect("first worker");
  assert_eq!(sched.register_worker(repo(1), worker(2)), Err(DomainError::WorkerCapacityExceeded));
  assert_eq!(sched.pools[0].slots.len(), 1);
}

#[test]
fn add_pool_reports_duplicate_worker_before_stale_epoch() {
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(pool_with_worker(1, 7)).expect("add repo 1");
  let mut pool = pool_with_worker(2, 7);
  let mut issued = epoch(5);
  enqueue_task(&mut pool, TaskKey::new(52, 1), vec![issue(5201)], None, vec![], PriorityTier::Normal).expect("enq");
  schedule_next(&mut pool, worker(7), &healthy_budget(), false, &mut issued, ts(10)).expect("assign epoch 5");
  let snap = sched.clone();
  assert_eq!(sched.add_pool(pool), Err(DomainError::DuplicateWorkerKey));
  assert_eq!(sched, snap);
}

fn is_poison_pill_notify(effect: &DomainEffect, key: TaskKey, pr_no: PrNumber) -> bool {
  matches!(
    effect,
    DomainEffect::NotifyLieutenant {
      task_key,
      pr_number: Some(linked),
      reason: EscalationReason::PoisonPill { .. },
      ..
    } if *task_key == key && *linked == pr_no
  )
}

#[test]
fn heartbeat_fast_fail_at_retry_limit_escalates_and_notifies() {
  let k = TaskKey::new(50, 1);
  let (mut pool, _next_ep) = single_worker_pool_with_pr_task(k, 5001, 5001);
  let retry = RetryPolicy::new(RetryLimit::new(1).expect("limit"), vec![dur(30)]).expect("policy");
  let out = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Errored, has_worktree_process: false },
    &HeartbeatPolicy::default_policy(),
    &retry,
    ts(20),
  )
  .expect("heartbeat");
  assert!(pool.tasks[0].active_lease.is_none());
  assert_eq!(pool.tasks[0].state, TaskState::Escalated);
  assert!(out.effects.iter().any(|e| is_poison_pill_notify(e, k, pr(5001))));
}

#[test]
fn ejected_observation_at_retry_limit_escalates_and_notifies_with_task_pr() {
  let k = TaskKey::new(51, 1);
  let (mut pool, _next_ep) = single_worker_pool_with_pr_task(k, 5101, 5101);
  let retry = RetryPolicy::new(RetryLimit::new(1).expect("limit"), vec![dur(30)]).expect("policy");
  on_merge_queue_entered(&mut pool, pr(5101), ts(50)).expect("enter");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
  let ejected =
    observation(Some(k), vec![], vec![], Some(pr(5101)), 100, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  let out =
    apply_github_observation(&mut pool, TaskKey::new(51, 9), ejected, &retry, dur(120), ts(100)).expect("eject");
  assert_eq!(pool.tasks[0].state, TaskState::Escalated);
  assert_eq!(pool.tasks[0].pr_number, Some(pr(5101)));
  assert!(out.effects.iter().any(|e| is_poison_pill_notify(e, k, pr(5101))));
}

#[test]
fn ejected_observation_without_payload_pr_uses_task_pr_and_escalates() {
  let k = TaskKey::new(52, 1);
  let (mut pool, _next_ep) = single_worker_pool_with_pr_task(k, 5201, 5201);
  let retry = RetryPolicy::new(RetryLimit::new(1).expect("limit"), vec![dur(30)]).expect("policy");
  on_merge_queue_entered(&mut pool, pr(5201), ts(50)).expect("enter");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
  let ejected = observation(Some(k), vec![], vec![], None, 100, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  let out =
    apply_github_observation(&mut pool, TaskKey::new(52, 9), ejected, &retry, dur(120), ts(100)).expect("eject");
  assert_eq!(pool.tasks[0].state, TaskState::Escalated);
  assert_eq!(pool.tasks[0].pr_number, Some(pr(5201)));
  assert!(out.effects.iter().any(|e| is_poison_pill_notify(e, k, pr(5201))));
}

#[test]
fn coderabbit_ignored_ejection_does_not_block_later_queue_entry_and_ejection() {
  let k = TaskKey::new(40, 1);
  let (mut pool, next_ep) = single_worker_pool_with_pr_task(k, 4001, 4001);
  let retry = default_retry_policy();
  let ejected =
    observation(Some(k), vec![], vec![], Some(pr(4001)), 100, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  let in_mq = observation(Some(k), vec![], vec![], Some(pr(4001)), 100, ObservedGitHubState::InMergeQueue);

  apply_github_observation(&mut pool, TaskKey::new(40, 9), ejected.clone(), &retry, dur(120), ts(100)).expect("early");
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);
  apply_github_observation(&mut pool, TaskKey::new(40, 9), in_mq, &retry, dur(120), ts(101)).expect("entry");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
  assert_eq!(pool.slots[0].state, WorkerSlotState::Idle);
  apply_github_observation(&mut pool, TaskKey::new(40, 9), ejected.clone(), &retry, dur(120), ts(102)).expect("eject");
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  assert_eq!(pool.tasks[0].retry.attempts.get(), 1);
  apply_github_observation(&mut pool, TaskKey::new(40, 9), ejected, &retry, dur(120), ts(103)).expect("replay");
  assert_eq!(pool.tasks[0].retry.attempts.get(), 1);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn coderabbit_merge_queue_entry_and_recovery_promotion_leave_local_deque() {
  let mut pool = RepoPool::new(repo(13), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");
  let k_a = TaskKey::new(41, 1);
  let k_b = TaskKey::new(41, 2);
  let k_c = TaskKey::new(41, 3);
  enqueue_task(&mut pool, k_a, vec![issue(4101)], None, vec![], PriorityTier::Normal).expect("a");
  enqueue_task(&mut pool, k_b, vec![issue(4102)], None, vec![], PriorityTier::Normal).expect("b");
  enqueue_task(&mut pool, k_c, vec![issue(4103)], None, vec![issue(9903)], PriorityTier::Normal).expect("c");
  pool.enqueue_local_task(worker(1), k_a).expect("a local");
  pool.enqueue_local_task(worker(1), k_b).expect("b local");
  pool.enqueue_local_task(worker(1), k_c).expect("c local");

  reprioritize_task(&mut pool, k_b, PriorityTier::MergeQueueRecovery).expect("promote b");
  assert_eq!(pool.slots[0].local_deque.entries, vec![k_a, k_c]);
  assert!(pool.global_queue.entries.contains(&k_b));

  link_pr_to_task(&mut pool, k_c, pr(4103)).expect("link c");
  on_merge_queue_entered(&mut pool, pr(4103), ts(100)).expect("c enters mq");
  assert_eq!(pool.slots[0].local_deque.entries, vec![k_a]);
}

#[test]
fn coderabbit_batch_epoch_preflight_counts_only_possible_assignments() {
  let mut pool = RepoPool::new(repo(14), MaxWorkers::new(2).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  pool.register_worker(worker(2)).expect("w2");
  enqueue_task(&mut pool, TaskKey::new(42, 1), vec![issue(4201)], None, vec![], PriorityTier::Normal).expect("enq");
  let mut next_ep = epoch(u64::MAX - 1);
  let out = schedule_and_steal(&mut pool, &healthy_budget(), false, &mut next_ep, ts(100)).expect("single assignment");
  assert_eq!(out.effects.len(), 1);
  assert_eq!(next_ep, epoch(u64::MAX));
}

#[test]
fn coderabbit_relinked_task_ignores_previous_pr_and_rejects_relink_after_merge() {
  let mut pool = RepoPool::new(repo(15), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(43, 1);
  enqueue_task(&mut pool, k, vec![issue(4301)], None, vec![], PriorityTier::Normal).expect("enq");
  let first = observation(Some(k), vec![], vec![], Some(pr(4301)), 200, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(43, 9), first, &retry, dur(120), ts(200)).expect("pr1");
  link_pr_to_task(&mut pool, k, pr(4302)).expect("replace");

  let mut stale_merge = observation(Some(k), vec![], vec![], Some(pr(4301)), 150, ObservedGitHubState::Merged);
  stale_merge.closed_issues = vec![issue(4301)];
  let out =
    apply_github_observation(&mut pool, TaskKey::new(43, 9), stale_merge, &retry, dur(120), ts(300)).expect("old");
  assert_eq!(out.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool.tasks[0].pr_number, Some(pr(4302)));
  assert_eq!(pool.tasks[0].state, TaskState::Queued);

  let merged = observation(Some(k), vec![], vec![], Some(pr(4302)), 400, ObservedGitHubState::Merged);
  apply_github_observation(&mut pool, TaskKey::new(43, 9), merged, &retry, dur(120), ts(400)).expect("merged");
  assert_eq!(pool.tasks[0].state, TaskState::AwaitingIssueClose);
  assert_eq!(link_pr_to_task(&mut pool, k, pr(4303)), Err(DomainError::InvalidStateTransition));
  link_pr_to_task(&mut pool, k, pr(4302)).expect("same pr relink stays valid");
}

#[test]
fn coderabbit_ignored_direct_queue_entry_after_merge_keeps_watermark() {
  let mut pool = RepoPool::new(repo(16), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(44, 1);
  enqueue_task(&mut pool, k, vec![issue(4401), issue(4402)], None, vec![], PriorityTier::Normal).expect("enq");
  let mut merged = observation(Some(k), vec![], vec![], Some(pr(4401)), 100, ObservedGitHubState::Merged);
  merged.closed_issues = vec![issue(4401)];
  apply_github_observation(&mut pool, TaskKey::new(44, 9), merged, &retry, dur(120), ts(100)).expect("merged");
  assert_eq!(pool.tasks[0].state, TaskState::AwaitingIssueClose);

  let ign = on_merge_queue_entered(&mut pool, pr(4401), ts(102)).expect("ignored entry");
  assert_eq!(ign.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  let mut closed = observation(Some(k), vec![], vec![], Some(pr(4401)), 101, ObservedGitHubState::Merged);
  closed.closed_issues = vec![issue(4401), issue(4402)];
  apply_github_observation(&mut pool, TaskKey::new(44, 9), closed, &retry, dur(120), ts(110)).expect("closed");
  assert_eq!(pool.tasks[0].state, TaskState::Completed);
}

#[test]
fn coderabbit_observations_for_other_prs_never_replace_the_linked_pr() {
  let mut pool = RepoPool::new(repo(17), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(45, 1);
  enqueue_task(&mut pool, k, vec![issue(4501)], None, vec![], PriorityTier::Normal).expect("enq");
  link_pr_to_task(&mut pool, k, pr(10)).expect("p10");
  link_pr_to_task(&mut pool, k, pr(11)).expect("p11");
  link_pr_to_task(&mut pool, k, pr(12)).expect("p12");
  let old = observation(Some(k), vec![], vec![], Some(pr(10)), 50, ObservedGitHubState::Open);
  let out = apply_github_observation(&mut pool, TaskKey::new(45, 9), old, &retry, dur(120), ts(60)).expect("old pr");
  assert_eq!(out.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool.tasks[0].pr_number, Some(pr(12)));

  let merged = observation(Some(k), vec![], vec![], Some(pr(12)), 100, ObservedGitHubState::Merged);
  apply_github_observation(&mut pool, TaskKey::new(45, 9), merged, &retry, dur(120), ts(100)).expect("merged");
  assert_eq!(pool.tasks[0].state, TaskState::AwaitingIssueClose);
  let other = observation(Some(k), vec![issue(4501)], vec![], Some(pr(13)), 200, ObservedGitHubState::Open);
  let out2 = apply_github_observation(&mut pool, TaskKey::new(45, 9), other, &retry, dur(120), ts(200)).expect("p13");
  assert_eq!(out2.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool.tasks[0].pr_number, Some(pr(12)));
  let mut closed = observation(Some(k), vec![], vec![], Some(pr(12)), 300, ObservedGitHubState::Merged);
  closed.closed_issues = vec![issue(4501)];
  apply_github_observation(&mut pool, TaskKey::new(45, 9), closed, &retry, dur(120), ts(300)).expect("closed");
  assert_eq!(pool.tasks[0].state, TaskState::Completed);
}

#[test]
fn coderabbit_direct_queue_entry_replay_after_ejection_keeps_replacement_lease() {
  let k = TaskKey::new(46, 1);
  let (mut pool, mut next_ep) = single_worker_pool_with_pr_task(k, 4601, 4601);
  let retry = default_retry_policy();
  on_merge_queue_entered(&mut pool, pr(4601), ts(100)).expect("enter");
  let ejected =
    observation(Some(k), vec![], vec![], Some(pr(4601)), 100, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  apply_github_observation(&mut pool, TaskKey::new(46, 9), ejected, &retry, dur(120), ts(100)).expect("eject");
  tick_cooldown(&mut pool, ts(1000));
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(1000)).expect("reassign");
  let lease = pool.tasks[0].active_lease;
  let out = on_merge_queue_entered(&mut pool, pr(4601), ts(100)).expect("replay");
  assert_eq!(out.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool.tasks[0].active_lease, lease);
  on_merge_queue_entered(&mut pool, pr(4601), ts(1100)).expect("newer entry");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn coderabbit_ignored_ejection_does_not_advance_watermark() {
  let mut pool = RepoPool::new(repo(18), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(47, 1);
  enqueue_task(&mut pool, k, vec![issue(4701)], None, vec![], PriorityTier::Normal).expect("enq");
  let open = observation(Some(k), vec![], vec![], Some(pr(4701)), 100, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(47, 9), open, &retry, dur(120), ts(100)).expect("open");
  let ejected =
    observation(Some(k), vec![], vec![], Some(pr(4701)), 120, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  apply_github_observation(&mut pool, TaskKey::new(47, 9), ejected, &retry, dur(120), ts(120)).expect("ignored");
  let in_mq = observation(Some(k), vec![], vec![], Some(pr(4701)), 110, ObservedGitHubState::InMergeQueue);
  apply_github_observation(&mut pool, TaskKey::new(47, 9), in_mq, &retry, dur(120), ts(125)).expect("entry");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
}

#[test]
fn coderabbit_merge_and_observed_recovery_priority_leave_local_deque() {
  let mut pool = RepoPool::new(repo(19), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let retry = default_retry_policy();
  let k_a = TaskKey::new(48, 1);
  let k_b = TaskKey::new(48, 2);
  enqueue_task(&mut pool, k_a, vec![issue(4801)], None, vec![], PriorityTier::Normal).expect("a");
  enqueue_task(&mut pool, k_b, vec![issue(4802)], None, vec![], PriorityTier::Normal).expect("b");
  pool.enqueue_local_task(worker(1), k_a).expect("a local");
  pool.enqueue_local_task(worker(1), k_b).expect("b local");

  let mut recovery = observation(Some(k_b), vec![], vec![], None, 100, ObservedGitHubState::Open);
  recovery.base_priority = Some(PriorityTier::MergeQueueRecovery);
  apply_github_observation(&mut pool, TaskKey::new(48, 9), recovery, &retry, dur(120), ts(100)).expect("prio");
  assert_eq!(pool.slots[0].local_deque.entries, vec![k_a]);
  assert!(pool.global_queue.entries.contains(&k_b));

  let mut merged = observation(Some(k_a), vec![], vec![], Some(pr(4801)), 100, ObservedGitHubState::Merged);
  merged.closed_issues = vec![issue(4801)];
  apply_github_observation(&mut pool, TaskKey::new(48, 9), merged, &retry, dur(120), ts(100)).expect("merged");
  assert_eq!(pool.tasks[0].state, TaskState::Completed);
  assert!(pool.slots[0].local_deque.entries.is_empty());
}

#[test]
fn coderabbit_inapplicable_lifecycle_observations_change_nothing() {
  let mut pool = RepoPool::new(repo(20), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(49, 1);
  enqueue_task(&mut pool, k, vec![issue(4901)], None, vec![], PriorityTier::Normal).expect("enq");
  let open = observation(Some(k), vec![], vec![], Some(pr(4901)), 100, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(49, 9), open, &retry, dur(120), ts(100)).expect("open");
  let snap = pool.clone();

  // Webhook の無視された脱落は依存・PR 更新時刻・Webhook ウォーターマークのいずれも変更しない。
  let mut ejected = observation(
    Some(k),
    vec![],
    vec![issue(9904)],
    Some(pr(4901)),
    120,
    ObservedGitHubState::Ejected(EjectionReason::CiFailed),
  );
  ejected.fetch_started_at = ts(125);
  let out = apply_github_observation(&mut pool, TaskKey::new(49, 9), ejected, &retry, dur(120), ts(125)).expect("ej");
  assert_eq!(out.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool, snap);

  let mut poll = observation(Some(k), vec![], vec![], Some(pr(4901)), 110, ObservedGitHubState::InMergeQueue);
  poll.source = ObservationSource::GraphQlPoll;
  poll.fetch_started_at = ts(115);
  apply_github_observation(&mut pool, TaskKey::new(49, 9), poll, &retry, dur(120), ts(130)).expect("poll entry");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);
  assert_eq!(link_pr_to_task(&mut pool, k, pr(4902)), Err(DomainError::InvalidStateTransition));
}

#[test]
fn coderabbit_ignored_keyed_queue_entry_after_merge_keeps_watermark() {
  let mut pool = RepoPool::new(repo(21), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(50, 1);
  enqueue_task(&mut pool, k, vec![issue(5001), issue(5002)], None, vec![], PriorityTier::Normal).expect("enq");
  let mut merged = observation(Some(k), vec![], vec![], Some(pr(5001)), 100, ObservedGitHubState::Merged);
  merged.closed_issues = vec![issue(5001)];
  apply_github_observation(&mut pool, TaskKey::new(50, 9), merged, &retry, dur(120), ts(100)).expect("merged");
  let entry = observation(Some(k), vec![], vec![], Some(pr(5001)), 102, ObservedGitHubState::InMergeQueue);
  let ign = apply_github_observation(&mut pool, TaskKey::new(50, 9), entry, &retry, dur(120), ts(102)).expect("entry");
  assert_eq!(ign.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  let mut closed = observation(Some(k), vec![], vec![], Some(pr(5001)), 101, ObservedGitHubState::Merged);
  closed.closed_issues = vec![issue(5001), issue(5002)];
  apply_github_observation(&mut pool, TaskKey::new(50, 9), closed, &retry, dur(120), ts(110)).expect("closed");
  assert_eq!(pool.tasks[0].state, TaskState::Completed);
}

#[test]
fn wf6_relinked_issue_drops_internalized_blocker_in_merge_queue() {
  // `Blocked` のまま `InMergeQueue` に入ったタスクへ、既存の依存 Issue を `linked_issues` に取り込む観測が届いても、
  // 取り込まれた Issue を `blocked_by_issues` に自己依存として残さない（`WellFormed` 条件 6）。
  let mut pool = RepoPool::new(repo(22), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(51, 1);
  enqueue_task(&mut pool, k, vec![issue(5101)], None, vec![issue(5105)], PriorityTier::Normal).expect("enq");
  assert_eq!(pool.tasks[0].state, TaskState::Blocked);
  link_pr_to_task(&mut pool, k, pr(5110)).expect("link");
  on_merge_queue_entered(&mut pool, pr(5110), ts(100)).expect("entered");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);

  let relinked =
    observation(Some(k), vec![issue(5101), issue(5105)], vec![], Some(pr(5110)), 200, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(51, 9), relinked, &retry, dur(120), ts(200)).expect("relinked");
  assert_eq!(pool.tasks[0].linked_issues, vec![issue(5101), issue(5105)]);
  assert_eq!(pool.tasks[0].blocked_by_issues, vec![]);
  assert_well_formed(&pool, epoch(1));
}

/// 試験用の決定的な疑似乱数列（線形合同法）。
struct Lcg(u64);

impl Lcg {
  fn next(&mut self, bound: u64) -> u64 {
    self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (self.0 >> 33) % bound
  }

  fn issues(&mut self, max_len: u64) -> Vec<IssueNumber> {
    let len = self.next(max_len + 1);
    (0..len).map(|_| issue(1 + self.next(8))).collect()
  }

  fn task_key(&mut self, issued: u64) -> TaskKey {
    TaskKey::new(0, 1 + self.next(issued.max(1)))
  }

  fn orca_status(&mut self) -> OrcaWorkerStatus {
    match self.next(5) {
      | 0 => OrcaWorkerStatus::Working,
      | 1 => OrcaWorkerStatus::Idle,
      | 2 => OrcaWorkerStatus::Completed,
      | 3 => OrcaWorkerStatus::Errored,
      | _ => OrcaWorkerStatus::QuotaPaused,
    }
  }

  fn observed_state(&mut self) -> ObservedGitHubState {
    match self.next(4) {
      | 0 => ObservedGitHubState::Open,
      | 1 => ObservedGitHubState::InMergeQueue,
      | 2 => ObservedGitHubState::Merged,
      | _ => ObservedGitHubState::Ejected(EjectionReason::CiFailed),
    }
  }
}

/// 公開遷移を無作為に適用し、各ステップの後で `WellFormed` と同じ条件が保たれることを確かめる
/// （Lean の保存証明に先立つ、不変条件の帰納性の反例探索）。
#[test]
fn well_formed_is_preserved_by_random_public_transitions() {
  let budget = healthy_budget();
  // 失敗 2 回で `Escalated` に届くよう、上限を小さくする。
  let retry = RetryPolicy::new(RetryLimit::new(2).expect("limit"), vec![dur(30)]).expect("retry policy");
  let hb = HeartbeatPolicy::default_policy();
  // 到達した状態の網羅（空振りでないことの確認）。
  let mut seen_states: Vec<TaskState> = Vec::new();
  let mut seen_draining = false;
  for seed in 0..300_u64 {
    let mut rng = Lcg(seed);
    let mut pool = RepoPool::new(repo(1), MaxWorkers::new(3).expect("mw"));
    let mut next_ep = epoch(1);
    let mut issued: u64 = 0;
    let mut now: u64 = 1_000;
    for w in 1..=3_u32 {
      pool.register_worker(worker(w)).expect("register");
    }
    for _ in 0..120 {
      now += rng.next(400);
      let at = ts(now);
      match rng.next(17) {
        | 0 | 1 => {
          issued += 1;
          let linked = rng.issues(3);
          let blocked = rng.issues(2);
          let _ = enqueue_task(&mut pool, TaskKey::new(0, issued), linked, None, blocked, PriorityTier::Normal);
        },
        | 2 => {
          let _ = link_pr_to_task(&mut pool, rng.task_key(issued), pr(1 + rng.next(4)));
        },
        | 3 | 4 => {
          let _ = schedule_and_steal(&mut pool, &budget, false, &mut next_ep, at);
        },
        | 5 => {
          let w = worker(1 + u32::try_from(rng.next(3)).expect("worker index"));
          let signal =
            CompositeHeartbeatSignal { orca_status: rng.orca_status(), has_worktree_process: rng.next(2) == 0 };
          let _ = evaluate_heartbeat(&mut pool, w, signal, &hb, &retry, at);
        },
        | 6 => {
          if let Some(t) = pool.tasks.iter().find(|t| t.active_lease.is_some()) {
            let (key, lease_epoch) = (t.key, t.active_lease.map(|l| l.epoch).expect("lease"));
            let closed = rng.issues(3);
            let _ = verify_fencing_and_complete(&mut pool, key, lease_epoch, &closed, at);
          }
        },
        | 7 => {
          let p = pr(1 + rng.next(4));
          match rng.next(3) {
            | 0 => {
              let _ = on_merge_queue_entered(&mut pool, p, at);
            },
            | 1 => {
              let closed = rng.issues(3);
              let _ = on_merge_queue_merged(&mut pool, p, &closed, at);
            },
            | _ => {
              let _ = on_merge_queue_ejected(&mut pool, p, EjectionReason::MergeConflict, &retry, at);
            },
          }
        },
        | 8 | 9 => {
          issued += 1;
          let task_key = if rng.next(2) == 0 { Some(rng.task_key(issued)) } else { None };
          let mut obs = observation(
            task_key,
            rng.issues(3),
            rng.issues(2),
            if rng.next(2) == 0 { Some(pr(1 + rng.next(4))) } else { None },
            now,
            rng.observed_state(),
          );
          obs.closed_issues = rng.issues(3);
          let _ = apply_github_observation(&mut pool, TaskKey::new(0, issued), obs, &retry, dur(60), at);
        },
        | 10 => {
          let _ = tick_cooldown(&mut pool, at);
          let _ = promote_stale_prs(&mut pool, dur(300), at);
        },
        | 11 => {
          let key = rng.task_key(issued);
          let _ = match rng.next(4) {
            | 0 => exclude_task(&mut pool, key, rng.next(2) == 0),
            | 1 => unexclude_task(&mut pool, key, rng.next(2) == 0),
            | 2 => reprioritize_task(&mut pool, key, PriorityTier::MergeQueueRecovery),
            | _ => recover_escalated_task(&mut pool, key),
          };
        },
        | 12 => {
          let _ = if rng.next(2) == 0 { pause_repo(&mut pool) } else { resume_repo(&mut pool) };
        },
        | 13 => {
          let key = rng.task_key(issued);
          let closed = rng.issues(3);
          let _ = if rng.next(2) == 0 {
            complete_awaiting_task_manually(&mut pool, key)
          } else {
            verify_merged_issue_closures(&mut pool, key, &closed, dur(60), at)
          };
          let _ = match rng.next(4) {
            | 0 => {
              escalate_task(&mut pool, key, ExternalEscalationCause::RestrictedAction(RestrictedAction::ForcePush))
            },
            | 1 => escalate_task(&mut pool, key, ExternalEscalationCause::UnpushedDiffUnsafe),
            | 2 => complete_escalated_task(&mut pool, key),
            | _ => Ok(worksteal_domain::TransitionOutcome::empty()),
          };
        },
        | 14 => {
          let raw = 1 + u16::try_from(rng.next(3)).expect("max workers");
          let _ = apply_max_workers_reload(&mut pool, MaxWorkers::new(raw).expect("mw"));
        },
        | 15 => {
          let w = worker(1 + u32::try_from(rng.next(3)).expect("worker index"));
          let _ = pool.recover_faulted_worker(w);
          let _ = pool.register_worker(w);
        },
        | _ => {
          let w = worker(1 + u32::try_from(rng.next(3)).expect("worker index"));
          let _ = pool.enqueue_local_task(w, rng.task_key(issued));
        },
      }
      assert_well_formed(&pool, next_ep);
      assert!(is_well_formed(&pool, next_ep), "is_well_formed disagrees with assert_well_formed");
      for t in &pool.tasks {
        if !seen_states.contains(&t.state) {
          seen_states.push(t.state);
        }
      }
      seen_draining |= pool.slots.iter().any(|s| s.state == WorkerSlotState::Draining && s.current_task.is_some());
    }
  }
  for state in [
    TaskState::Blocked,
    TaskState::Queued,
    TaskState::Assigned,
    TaskState::InMergeQueue,
    TaskState::AwaitingIssueClose,
    TaskState::Cooldown,
    TaskState::Completed,
    TaskState::Escalated,
  ] {
    assert!(seen_states.contains(&state), "random walk never reached {state:?}");
  }
  assert!(seen_draining, "random walk never paused a leased slot");
}

#[test]
fn merge_queue_blockers_return_when_internalized_issue_becomes_external_again() {
  // `InMergeQueue` 中に依存 Issue が一度 `linked_issues` に取り込まれ、後の観測で外れた場合、外部依存として
  // `blocked_by_issues` に戻り、脱落・`Cooldown` 解除後も `Blocked` に留まる。
  let mut pool = RepoPool::new(repo(23), MaxWorkers::new(1).expect("mw"));
  let retry = default_retry_policy();
  let k = TaskKey::new(52, 1);
  enqueue_task(&mut pool, k, vec![issue(5201)], None, vec![issue(5202)], PriorityTier::Normal).expect("enq");
  link_pr_to_task(&mut pool, k, pr(5210)).expect("link");
  on_merge_queue_entered(&mut pool, pr(5210), ts(100)).expect("entered");
  assert_eq!(pool.tasks[0].state, TaskState::InMergeQueue);

  let absorbed = observation(
    Some(k),
    vec![issue(5201), issue(5202)],
    vec![issue(5202)],
    Some(pr(5210)),
    200,
    ObservedGitHubState::Open,
  );
  apply_github_observation(&mut pool, TaskKey::new(52, 9), absorbed, &retry, dur(120), ts(200)).expect("absorbed");
  assert_eq!(pool.tasks[0].blocked_by_issues, vec![]);
  assert_well_formed(&pool, epoch(1));

  let released =
    observation(Some(k), vec![issue(5201)], vec![issue(5202)], Some(pr(5210)), 300, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(52, 9), released, &retry, dur(120), ts(300)).expect("released");
  assert_eq!(pool.tasks[0].linked_issues, vec![issue(5201)]);
  assert_eq!(pool.tasks[0].blocked_by_issues, vec![issue(5202)]);
  assert_well_formed(&pool, epoch(1));

  on_merge_queue_ejected(&mut pool, pr(5210), EjectionReason::CiFailed, &retry, ts(400)).expect("ejected");
  assert_eq!(pool.tasks[0].state, TaskState::Cooldown);
  tick_cooldown(&mut pool, ts(10_000));
  assert_eq!(pool.tasks[0].state, TaskState::Blocked);
  assert_well_formed(&pool, epoch(1));
}

// ---- 段 2 追補（G1・Q3・G7・G2・G3・G4）の回帰テスト ----

fn worker_idle() -> CompositeHeartbeatSignal {
  CompositeHeartbeatSignal { orca_status: OrcaWorkerStatus::Idle, has_worktree_process: false }
}

/// 稼働ワーカー 2 本（各 1 タスク担当）、`Blocked` 1 件、`Queued` 1 件を持つ整合したプール。
fn rich_pool() -> (RepoPool, FencingEpoch) {
  let mut pool = RepoPool::new(repo(60), MaxWorkers::new(3).expect("mw"));
  for w in 1..=3_u32 {
    pool.register_worker(worker(w)).expect("register");
  }
  let mut next_ep = epoch(1);
  enqueue_task(&mut pool, TaskKey::new(60, 1), vec![issue(1)], None, vec![], PriorityTier::Normal).expect("a");
  enqueue_task(&mut pool, TaskKey::new(60, 2), vec![issue(2)], None, vec![], PriorityTier::Normal).expect("b");
  link_pr_to_task(&mut pool, TaskKey::new(60, 1), pr(10)).expect("pr a");
  link_pr_to_task(&mut pool, TaskKey::new(60, 2), pr(20)).expect("pr b");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(10)).expect("assign 1");
  schedule_next(&mut pool, worker(2), &healthy_budget(), false, &mut next_ep, ts(10)).expect("assign 2");
  enqueue_task(&mut pool, TaskKey::new(60, 3), vec![issue(3)], None, vec![issue(9)], PriorityTier::Normal).expect("c");
  enqueue_task(&mut pool, TaskKey::new(60, 4), vec![issue(4), issue(5)], None, vec![], PriorityTier::Normal)
    .expect("d");
  (pool, next_ep)
}

fn task_idx(pool: &RepoPool, key: TaskKey) -> usize {
  pool.tasks.iter().position(|t| t.key == key).expect("task exists")
}

fn assigned_to(pool: &RepoPool, w: WorkerKey) -> TaskKey {
  pool.slots.iter().find(|s| s.worker_key == w).and_then(|s| s.current_task).expect("slot is busy")
}

#[test]
fn escalate_task_rejects_missing_and_terminal_tasks_without_mutation() {
  let (mut pool, _) = rich_pool();
  let cause = ExternalEscalationCause::RestrictedAction(RestrictedAction::DesignApproval);
  let before = pool.clone();
  assert_eq!(escalate_task(&mut pool, TaskKey::new(99, 99), cause), Err(DomainError::TaskNotFound));
  assert_eq!(pool, before);

  let done = TaskKey::new(60, 4);
  let idx = task_idx(&pool, done);
  pool.tasks[idx].state = TaskState::Completed;
  pool.global_queue.remove_key(done);
  let before = pool.clone();
  assert_eq!(escalate_task(&mut pool, done, cause), Err(DomainError::InvalidStateTransition));
  assert_eq!(pool, before);

  let k = TaskKey::new(60, 3);
  escalate_task(&mut pool, k, ExternalEscalationCause::UnpushedDiffUnsafe).expect("blocked task escalates");
  let before = pool.clone();
  assert_eq!(escalate_task(&mut pool, k, cause), Err(DomainError::InvalidStateTransition));
  assert_eq!(pool, before);
}

#[test]
fn escalate_task_releases_lease_interrupts_worker_and_notifies_lieutenant() {
  let (mut pool, next_ep) = rich_pool();
  let k = assigned_to(&pool, worker(1));
  let idx = task_idx(&pool, k);
  let lease = pool.tasks[idx].active_lease.expect("lease");
  let attempts = pool.tasks[idx].retry.attempts;
  let pr_no = pool.tasks[idx].pr_number;

  let out = escalate_task(&mut pool, k, ExternalEscalationCause::RestrictedAction(RestrictedAction::ForcePush))
    .expect("escalate");
  let reason = EscalationReason::RestrictedAction(RestrictedAction::ForcePush);
  assert_eq!(
    out.events,
    vec![
      DomainEvent::TaskStateChanged { task_key: k, from: TaskState::Assigned, to: TaskState::Escalated },
      DomainEvent::TaskEscalated { task_key: k, reason },
    ]
  );
  assert_eq!(
    out.effects,
    vec![
      DomainEffect::InterruptWorker { worker_key: worker(1), task_key: k, stale_epoch: lease.epoch },
      DomainEffect::NotifyLieutenant { task_key: k, pr_number: pr_no, reason, unclosed_issues: vec![] },
    ]
  );
  assert_eq!(pool.tasks[idx].state, TaskState::Escalated);
  assert_eq!(pool.tasks[idx].active_lease, None);
  assert_eq!(pool.tasks[idx].retry.attempts, attempts);
  assert_eq!(pool.tasks[idx].retry.next_retry_at, None);
  assert_eq!(pool.slots[0].state, WorkerSlotState::Idle);
  assert_eq!(pool.slots[0].current_task, None);
  assert!(!pool.global_queue.entries.contains(&k));
  assert_well_formed(&pool, next_ep);
  assert!(is_well_formed(&pool, next_ep));
}

#[test]
fn escalate_task_keeps_local_deque_entry_but_never_schedules_until_recovered() {
  let mut pool = RepoPool::new(repo(61), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let mut next_ep = epoch(1);
  let k = TaskKey::new(61, 1);
  enqueue_task(&mut pool, k, vec![issue(6101)], None, vec![], PriorityTier::Normal).expect("enq");
  pool.enqueue_local_task(worker(1), k).expect("local");
  pool.global_queue.push_unique(k);

  let out = escalate_task(&mut pool, k, ExternalEscalationCause::UnpushedDiffUnsafe).expect("escalate");
  assert_eq!(
    out.effects,
    vec![DomainEffect::NotifyLieutenant {
      task_key: k,
      pr_number: None,
      reason: EscalationReason::UnpushedDiffUnsafe,
      unclosed_issues: vec![],
    }]
  );
  assert!(pool.slots[0].local_deque.entries.contains(&k));
  assert!(!pool.global_queue.entries.contains(&k));
  assert_well_formed(&pool, next_ep);

  let none = schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(10)).expect("schedule");
  assert!(none.effects.is_empty());
  assert_eq!(pool.tasks[0].state, TaskState::Escalated);

  recover_escalated_task(&mut pool, k).expect("recover");
  schedule_next(&mut pool, worker(1), &healthy_budget(), false, &mut next_ep, ts(20)).expect("schedule again");
  assert_eq!(pool.tasks[0].state, TaskState::Assigned);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn escalate_task_from_cooldown_clears_retry_deadline() {
  let (mut pool, next_ep) = rich_pool();
  let k = assigned_to(&pool, worker(2));
  let retry = default_retry_policy();
  let hb = HeartbeatPolicy::default_policy();
  evaluate_heartbeat(&mut pool, worker(2), worker_idle(), &hb, &retry, ts(100)).expect("arm");
  evaluate_heartbeat(&mut pool, worker(2), worker_idle(), &hb, &retry, ts(100_000)).expect("expire");
  let idx = task_idx(&pool, k);
  assert_eq!(pool.tasks[idx].state, TaskState::Cooldown);
  assert!(pool.tasks[idx].retry.next_retry_at.is_some());

  escalate_task(&mut pool, k, ExternalEscalationCause::UnpushedDiffUnsafe).expect("escalate");
  assert_eq!(pool.tasks[idx].state, TaskState::Escalated);
  assert_eq!(pool.tasks[idx].retry.next_retry_at, None);
  assert_eq!(pool.tasks[idx].retry.attempts.get(), 1);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn complete_escalated_task_releases_issue_ownership() {
  let (mut pool, next_ep) = rich_pool();
  let k = TaskKey::new(60, 4);
  let before = pool.clone();
  assert_eq!(complete_escalated_task(&mut pool, TaskKey::new(99, 1)), Err(DomainError::TaskNotFound));
  assert_eq!(complete_escalated_task(&mut pool, k), Err(DomainError::InvalidStateTransition));
  assert_eq!(pool, before);

  escalate_task(&mut pool, k, ExternalEscalationCause::RestrictedAction(RestrictedAction::ExternalRepoOperation))
    .expect("escalate");
  assert_eq!(
    enqueue_task(&mut pool, TaskKey::new(60, 5), vec![issue(5)], None, vec![], PriorityTier::Normal),
    Err(DomainError::IssueAlreadyOwned)
  );
  let idx = task_idx(&pool, k);
  pool.tasks[idx].retry.attempts = AttemptCount::new(2);
  pool.tasks[idx].unclosed_issue_notified = true;

  let out = complete_escalated_task(&mut pool, k).expect("complete");
  assert_eq!(
    out.events,
    vec![DomainEvent::TaskStateChanged { task_key: k, from: TaskState::Escalated, to: TaskState::Completed }]
  );
  assert!(out.effects.is_empty());
  assert_eq!(pool.tasks[idx].state, TaskState::Completed);
  assert_eq!(pool.tasks[idx].retry.attempts.get(), 0);
  assert!(!pool.tasks[idx].unclosed_issue_notified);
  assert!(!pool.global_queue.entries.contains(&k));
  enqueue_task(&mut pool, TaskKey::new(60, 5), vec![issue(5)], None, vec![], PriorityTier::Normal)
    .expect("issue is free after completion");
  assert_well_formed(&pool, next_ep);
}

#[test]
fn escalated_task_ignores_merge_queue_and_merge_observations() {
  let (mut pool, next_ep) = rich_pool();
  let k = assigned_to(&pool, worker(1));
  let idx = task_idx(&pool, k);
  let pr_no = pool.tasks[idx].pr_number.expect("pr");
  escalate_task(&mut pool, k, ExternalEscalationCause::RestrictedAction(RestrictedAction::BranchProtectionChange))
    .expect("escalate");
  let retry = default_retry_policy();

  let before = pool.clone();
  let entered = on_merge_queue_entered(&mut pool, pr_no, ts(500)).expect("entered");
  assert_eq!(entered.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool, before);
  let merged = on_merge_queue_merged(&mut pool, pr_no, &[issue(1)], ts(501)).expect("merged");
  assert_eq!(merged.events, vec![DomainEvent::ObservationIgnored { task_key: Some(k) }]);
  assert_eq!(pool, before);
  assert_eq!(
    on_merge_queue_ejected(&mut pool, pr_no, EjectionReason::CiFailed, &retry, ts(502)),
    Err(DomainError::InvalidStateTransition)
  );
  assert_eq!(pool, before);

  // `InMergeQueue`・`Merged`・`Ejected` はメタデータだけを同期し、主状態・リース・スロット・キューは動かさない。
  for (at, state) in [
    (600, ObservedGitHubState::InMergeQueue),
    (601, ObservedGitHubState::Merged),
    (602, ObservedGitHubState::Ejected(EjectionReason::CiFailed)),
  ] {
    let mut obs = observation(Some(k), vec![], vec![], Some(pr_no), at, state);
    obs.closed_issues = vec![issue(1)];
    let out = apply_github_observation(&mut pool, TaskKey::new(99, 9), obs, &retry, dur(60), ts(at)).expect("obs");
    assert!(out.events.contains(&DomainEvent::ObservationIgnored { task_key: Some(k) }));
    assert!(out.effects.is_empty());
    assert_eq!(pool.tasks[idx].state, TaskState::Escalated);
    assert_eq!(pool.tasks[idx].active_lease, None);
    assert_eq!(pool.slots, before.slots);
    assert_eq!(pool.global_queue, before.global_queue);
  }

  // `Open` は主状態を動かさずメタデータだけを更新する。
  let open = observation(Some(k), vec![], vec![], Some(pr_no), 700, ObservedGitHubState::Open);
  apply_github_observation(&mut pool, TaskKey::new(99, 9), open, &retry, dur(60), ts(700)).expect("open");
  assert_eq!(pool.tasks[idx].state, TaskState::Escalated);
  assert_eq!(pool.tasks[idx].active_lease, None);
  assert_well_formed(&pool, next_ep);
}

#[test]
fn scheduler_set_host_budget_replaces_budget_only() {
  let mut sched = SchedulerState::new(healthy_budget(), epoch(3));
  sched.add_pool(pool_with_worker(1, 1)).expect("add");
  let before = sched.clone();
  let mut tight = healthy_budget();
  tight.kern_num_files_ratio_permille = Permille::new(500).expect("permille");
  sched.set_host_budget(tight);
  assert_eq!(sched.host_budget, tight);
  assert_eq!(sched.pools, before.pools);
  assert_eq!(sched.next_epoch, before.next_epoch);
  assert_eq!(sched.global_paused, before.global_paused);
}

#[test]
fn scheduler_remove_pool_checks_existence_then_busy_workers() {
  let (busy_pool, next_ep) = rich_pool();
  let mut sched = SchedulerState::new(healthy_budget(), next_ep);
  sched.add_pool(pool_with_worker(1, 11)).expect("add 1");
  sched.add_pool(busy_pool).expect("add busy");
  sched.add_pool(pool_with_worker(2, 12)).expect("add 2");
  let before = sched.clone();

  assert_eq!(sched.remove_pool(repo(99)), Err(DomainError::RepoNotFound));
  assert_eq!(sched, before);
  assert_eq!(sched.remove_pool(repo(60)), Err(DomainError::RepoHasBusyWorkers));
  assert_eq!(sched, before);

  let removed = sched.remove_pool(repo(1)).expect("remove idle repo");
  assert_eq!(removed, before.pools[0]);
  assert_eq!(sched.pools, vec![before.pools[1].clone(), before.pools[2].clone()]);
  assert_eq!(sched.next_epoch, before.next_epoch);
  sched.add_pool(pool_with_worker(1, 11)).expect("removed worker key is free again");
}

#[test]
fn add_pool_rejects_ill_formed_pool_after_earlier_checks() {
  let (pool, next_ep) = rich_pool();
  let mut broken = pool.clone();
  broken.tasks[3].linked_issues = vec![issue(5), issue(4)];
  let mut sched = SchedulerState::new(healthy_budget(), next_ep);
  assert_eq!(sched.add_pool(broken.clone()), Err(DomainError::PoolNotWellFormed));
  assert!(sched.pools.is_empty());

  // 既存の検査（`DuplicateRepoKey` → `DuplicateWorkerKey` → `StaleEpoch`）が `PoolNotWellFormed` より先に判定される。
  let mut behind = SchedulerState::new(healthy_budget(), epoch(1));
  assert_eq!(behind.add_pool(broken.clone()), Err(DomainError::StaleEpoch));
  sched.add_pool(pool_with_worker(9, 1)).expect("other repo with worker 1");
  assert_eq!(sched.add_pool(broken.clone()), Err(DomainError::DuplicateWorkerKey));
  let mut same_repo = SchedulerState::new(healthy_budget(), next_ep);
  same_repo.add_pool(RepoPool::new(repo(60), MaxWorkers::new(1).expect("mw"))).expect("repo 60");
  assert_eq!(same_repo.add_pool(broken), Err(DomainError::DuplicateRepoKey));

  let mut fresh = SchedulerState::new(healthy_budget(), next_ep);
  fresh.add_pool(pool).expect("well-formed pool is admitted");
}

fn assert_well_formed_holds(pool: &RepoPool, next_epoch: FencingEpoch) -> bool {
  std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| assert_well_formed(pool, next_epoch))).is_ok()
}

#[test]
fn is_well_formed_matches_assert_well_formed_on_single_field_corruptions() {
  let (base, next_ep) = rich_pool();
  assert!(is_well_formed(&base, next_ep));
  assert!(assert_well_formed_holds(&base, next_ep));
  let a = task_idx(&base, assigned_to(&base, worker(1)));
  let b = task_idx(&base, assigned_to(&base, worker(2)));
  let blocked = task_idx(&base, TaskKey::new(60, 3));
  let queued = task_idx(&base, TaskKey::new(60, 4));

  type Corruption = fn(&mut RepoPool, usize, usize, usize, usize);
  let corruptions: Vec<(&str, Corruption)> = vec![
    ("task_keys_nodup", |p, a, b, _, _| p.tasks[b].key = p.tasks[a].key),
    ("worker_keys_nodup", |p, _, _, _, _| p.slots[2].worker_key = p.slots[0].worker_key),
    ("slots_le_cap", |p, _, _, _, _| p.max_workers = MaxWorkers::new(2).expect("mw")),
    ("assigned_iff_lease (Assigned without lease)", |p, _, _, _, q| p.tasks[q].state = TaskState::Assigned),
    ("assigned_iff_lease (lease without Assigned)", |p, a, _, _, q| {
      p.tasks[q].active_lease = p.tasks[a].active_lease;
    }),
    ("lease_to_slot (task key)", |p, a, b, _, _| {
      let other = p.tasks[b].key;
      if let Some(l) = p.tasks[a].active_lease.as_mut() {
        l.task_key = other;
      }
    }),
    ("lease_to_slot (slot not leased)", |p, _, _, _, _| p.slots[0].state = WorkerSlotState::Faulted),
    ("slot_to_lease", |p, _, _, _, q| p.slots[2].current_task = Some(p.tasks[q].key)),
    ("leased_has_task", |p, _, _, _, _| p.slots[2].state = WorkerSlotState::Busy),
    ("epochs_lt_next", |p, a, _, _, _| {
      if let Some(l) = p.tasks[a].active_lease.as_mut() {
        l.epoch = FencingEpoch::new(1_000).expect("epoch");
      }
    }),
    ("epochs_nodup", |p, a, b, _, _| {
      let ea = p.tasks[a].active_lease.map(|l| l.epoch).expect("lease");
      if let Some(l) = p.tasks[b].active_lease.as_mut() {
        l.epoch = ea;
      }
    }),
    ("linked_sorted", |p, _, _, _, q| p.tasks[q].linked_issues = vec![issue(5), issue(4)]),
    ("blocked_sorted", |p, _, _, c, _| p.tasks[c].blocked_by_issues = vec![issue(9), issue(9)]),
    ("blocked_disj_linked", |p, _, _, c, _| p.tasks[c].blocked_by_issues = vec![issue(3)]),
    ("assigned_unblocked", |p, a, _, _, _| p.tasks[a].blocked_by_issues = vec![issue(9)]),
    ("issue_disjoint", |p, _, _, _, q| p.tasks[q].linked_issues = vec![issue(3), issue(5)]),
    ("pr_unique", |p, a, _, _, q| p.tasks[q].pr_number = p.tasks[a].pr_number),
  ];
  for (name, corrupt) in corruptions {
    let mut pool = base.clone();
    corrupt(&mut pool, a, b, blocked, queued);
    assert!(!is_well_formed(&pool, next_ep), "is_well_formed accepted a pool breaking {name}");
    assert!(!assert_well_formed_holds(&pool, next_ep), "assert_well_formed accepted a pool breaking {name}");
  }

  // `Completed` のタスクは Issue 排他・PR 一意の対象外（両者とも受理する）。
  let mut done = base.clone();
  done.tasks[queued].state = TaskState::Completed;
  done.tasks[queued].linked_issues = vec![issue(3), issue(5)];
  done.tasks[queued].pr_number = done.tasks[a].pr_number;
  assert!(is_well_formed(&done, next_ep));
  assert!(assert_well_formed_holds(&done, next_ep));
}

fn in_any_local_deque(pool: &RepoPool, key: TaskKey) -> bool {
  pool.slots.iter().any(|s| s.local_deque.entries.contains(&key))
}

#[test]
fn recover_escalated_task_keeps_local_deque_membership_without_global_duplicate() {
  let mut pool = RepoPool::new(repo(62), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let next_ep = epoch(1);
  let k = TaskKey::new(62, 1);
  enqueue_task(&mut pool, k, vec![issue(6201)], None, vec![], PriorityTier::Normal).expect("enq");
  pool.enqueue_local_task(worker(1), k).expect("local");
  assert!(!pool.global_queue.entries.contains(&k));

  escalate_task(&mut pool, k, ExternalEscalationCause::UnpushedDiffUnsafe).expect("escalate");
  assert!(in_any_local_deque(&pool, k));
  recover_escalated_task(&mut pool, k).expect("recover");
  assert_eq!(pool.tasks[0].state, TaskState::Queued);
  assert!(in_any_local_deque(&pool, k));
  assert!(!pool.global_queue.entries.contains(&k), "recovered task must not sit in both queues");
  assert_well_formed(&pool, next_ep);
}

#[test]
fn complete_escalated_task_removes_task_from_local_deques() {
  let mut pool = RepoPool::new(repo(63), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let next_ep = epoch(1);
  let k = TaskKey::new(63, 1);
  enqueue_task(&mut pool, k, vec![issue(6301)], None, vec![], PriorityTier::Normal).expect("enq");
  pool.enqueue_local_task(worker(1), k).expect("local");

  escalate_task(&mut pool, k, ExternalEscalationCause::RestrictedAction(RestrictedAction::DesignApproval))
    .expect("escalate");
  assert!(in_any_local_deque(&pool, k));
  complete_escalated_task(&mut pool, k).expect("complete");
  assert_eq!(pool.tasks[0].state, TaskState::Completed);
  assert!(!in_any_local_deque(&pool, k));
  assert!(!pool.global_queue.entries.contains(&k));
  assert_well_formed(&pool, next_ep);
}

#[test]
fn add_pool_checks_repo_key_then_worker_key_then_epoch() {
  // 先頭 3 条件（`RepoKey` 重複・`WorkerKey` 重複・古い epoch）と `WellFormed` 違反をすべて同時に満たす候補で検査順を固定する。
  let (pool, next_ep) = rich_pool();
  let mut broken = pool.clone();
  broken.tasks[3].linked_issues = vec![issue(5), issue(4)];
  let mut sched = SchedulerState::new(healthy_budget(), epoch(1));
  sched.add_pool(RepoPool::new(repo(60), MaxWorkers::new(1).expect("mw"))).expect("repo 60");
  sched.add_pool(pool_with_worker(9, 1)).expect("worker 1 in another repo");
  assert!(next_ep.get() > 1, "candidate holds leases not below the scheduler epoch");
  assert_eq!(sched.add_pool(broken.clone()), Err(DomainError::DuplicateRepoKey));

  let mut no_repo_dup = SchedulerState::new(healthy_budget(), epoch(1));
  no_repo_dup.add_pool(pool_with_worker(9, 1)).expect("worker 1 in another repo");
  assert_eq!(no_repo_dup.add_pool(broken.clone()), Err(DomainError::DuplicateWorkerKey));

  let mut only_stale = SchedulerState::new(healthy_budget(), epoch(1));
  assert_eq!(only_stale.add_pool(broken), Err(DomainError::StaleEpoch));
}

#[test]
fn escalated_task_absorbs_new_blockers_from_merge_queue_observations_before_recovery() {
  let retry = default_retry_policy();
  for (state, blocker) in [(ObservedGitHubState::InMergeQueue, 6401), (ObservedGitHubState::Merged, 6402)] {
    let mut pool = RepoPool::new(repo(64), MaxWorkers::new(1).expect("mw"));
    pool.register_worker(worker(1)).expect("w1");
    let next_ep = epoch(1);
    let k = TaskKey::new(64, 1);
    enqueue_task(&mut pool, k, vec![issue(6400)], None, vec![], PriorityTier::Normal).expect("enq");
    link_pr_to_task(&mut pool, k, pr(6410)).expect("link");
    escalate_task(&mut pool, k, ExternalEscalationCause::RestrictedAction(RestrictedAction::DesignApproval))
      .expect("escalate");

    let obs = observation(Some(k), vec![], vec![issue(blocker)], Some(pr(6410)), 700, state);
    apply_github_observation(&mut pool, TaskKey::new(99, 9), obs, &retry, dur(60), ts(700)).expect("obs");
    assert_eq!(pool.tasks[0].state, TaskState::Escalated, "{state:?} must not move an Escalated task");
    assert_eq!(pool.tasks[0].active_lease, None);
    assert_eq!(pool.tasks[0].blocked_by_issues, vec![issue(blocker)], "{state:?} must sync the new blocker");
    assert_well_formed(&pool, next_ep);

    recover_escalated_task(&mut pool, k).expect("recover");
    assert_eq!(pool.tasks[0].state, TaskState::Blocked, "recovery must respect the blocker from {state:?}");
    assert!(!pool.global_queue.entries.contains(&k));
    assert_well_formed(&pool, next_ep);
  }
}

#[test]
fn relinking_after_escalation_restarts_merge_closure_tracking_for_the_new_pr() {
  let mut pool = RepoPool::new(repo(65), MaxWorkers::new(1).expect("mw"));
  pool.register_worker(worker(1)).expect("w1");
  let next_ep = epoch(1);
  let k = TaskKey::new(65, 1);
  enqueue_task(&mut pool, k, vec![issue(6500)], None, vec![], PriorityTier::Normal).expect("enq");
  link_pr_to_task(&mut pool, k, pr(6510)).expect("link A");
  on_merge_queue_merged(&mut pool, pr(6510), &[], ts(100)).expect("A merged");
  assert_eq!(pool.tasks[0].state, TaskState::AwaitingIssueClose);
  let warned = verify_merged_issue_closures(&mut pool, k, &[], dur(60), ts(200)).expect("A grace");
  assert_eq!(warned.effects.len(), 1);
  assert!(pool.tasks[0].unclosed_issue_notified);

  escalate_task(&mut pool, k, ExternalEscalationCause::UnpushedDiffUnsafe).expect("escalate");
  link_pr_to_task(&mut pool, k, pr(6520)).expect("link B");
  assert_eq!(pool.tasks[0].pr_merged_at, None);
  assert!(!pool.tasks[0].unclosed_issue_notified);
  recover_escalated_task(&mut pool, k).expect("recover");

  on_merge_queue_merged(&mut pool, pr(6520), &[], ts(1000)).expect("B merged");
  assert_eq!(pool.tasks[0].state, TaskState::AwaitingIssueClose);
  assert_eq!(pool.tasks[0].pr_merged_at, Some(ts(1000)));
  let early = verify_merged_issue_closures(&mut pool, k, &[], dur(60), ts(1030)).expect("B before grace");
  assert!(early.effects.is_empty());
  let late = verify_merged_issue_closures(&mut pool, k, &[], dur(60), ts(1060)).expect("B after grace");
  assert_eq!(late.effects.len(), 1, "B must raise its own unclosed-issue warning");
  assert_well_formed(&pool, next_ep);

  // 同じ PR の再紐付けでは追跡状態を保つ（猶予と通知をやり直さない）。
  link_pr_to_task(&mut pool, k, pr(6520)).expect("same PR");
  assert_eq!(pool.tasks[0].pr_merged_at, Some(ts(1000)));
  assert!(pool.tasks[0].unclosed_issue_notified);
}
