//! `worksteal-domain` の全状態遷移・不変条件・境界条件を検証する網羅テストスイート。

use worksteal_domain::{
  AttemptCount, AuthorityDecision, CompositeHeartbeatSignal, DomainEffect, DomainError, DomainEvent, DurationSecs,
  EjectionReason, EscalationReason, FencingEpoch, GitHubObservation, GlobalHostBudget, HeartbeatPolicy, IssueNumber,
  MaxWorkers, ObservationSource, ObservedGitHubState, OrcaWorkerStatus, Permille, PrNumber, PriorityTier, RepoKey,
  RepoPool, RequestedAction, RestrictedAction, RetryLimit, RetryPolicy, SchedulerState, SlotLimit, TaskKey, TaskState,
  TimestampSecs, WorkerKey, WorkerSlotState, WorktreeHandoverDecision, WorktreePolicy, WorktreeState,
  all_issues_closed, apply_github_observation, apply_max_workers_reload, check_action_authority,
  check_restricted_action, complete_awaiting_task_manually, decide_worktree_handover, enqueue_task, evaluate_heartbeat,
  exclude_task, filter_internal_blockers, has_common_issue, link_pr_to_task, normalize_issue_list,
  on_merge_queue_ejected, on_merge_queue_entered, on_merge_queue_merged, pause_repo, promote_stale_prs,
  recover_escalated_task, reprioritize_task, resume_repo, schedule_and_steal, schedule_next, steal_task, tick_cooldown,
  unexclude_task, validate_max_workers_reload, verify_fencing, verify_fencing_and_complete,
  verify_fencing_and_update_status, verify_merged_issue_closures,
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
    active_lean_builds: 0,
    max_lean_builds: 1,
    active_apalache_runs: 0,
    max_apalache_runs: 1,
  }
}

fn assert_well_formed(pool: &RepoPool, next_epoch: FencingEpoch) {
  assert!(pool.slots.len() <= pool.max_workers.as_usize());
  assert!(pool.busy_count() <= pool.max_workers.as_usize());

  for (i, t1) in pool.tasks.iter().enumerate() {
    assert_eq!(t1.state == TaskState::Assigned, t1.active_lease.is_some());
    assert_eq!(t1.linked_issues, normalize_issue_list(&t1.linked_issues));
    assert!(!has_common_issue(&t1.linked_issues, &t1.blocked_by_issues));
    if let Some(lease) = t1.active_lease {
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
  full_budget.active_lean_builds = 1;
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
    CompositeHeartbeatSignal {
      orca_status: OrcaWorkerStatus::Working,
      has_worktree_process: true,
      has_heavy_queue_job: false,
    },
    &hb,
    &retry,
    ts(1800),
  )
  .expect("extend");
  assert_eq!(
    ext.events,
    vec![DomainEvent::LeaseExtended { task_key: k1, worker_key: worker(1), effective_activity_at: ts(1800) }]
  );

  // Idle without external process arms grace_deadline (+120s = 1920), then faults at 1920
  let arm = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal {
      orca_status: OrcaWorkerStatus::Idle,
      has_worktree_process: false,
      has_heavy_queue_job: false,
    },
    &hb,
    &retry,
    ts(1800),
  )
  .expect("arm grace");
  assert_eq!(
    arm.events,
    vec![DomainEvent::GraceDeadlineArmed { task_key: k1, worker_key: worker(1), deadline: ts(1920) }]
  );

  let fault = evaluate_heartbeat(
    &mut pool,
    worker(1),
    CompositeHeartbeatSignal {
      orca_status: OrcaWorkerStatus::Idle,
      has_worktree_process: false,
      has_heavy_queue_job: false,
    },
    &hb,
    &retry,
    ts(1920),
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
    CompositeHeartbeatSignal {
      orca_status: OrcaWorkerStatus::QuotaPaused,
      has_worktree_process: true,
      has_heavy_queue_job: true,
    },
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
    CompositeHeartbeatSignal {
      orca_status: OrcaWorkerStatus::Working,
      has_worktree_process: true,
      has_heavy_queue_job: false,
    },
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
    CompositeHeartbeatSignal {
      orca_status: OrcaWorkerStatus::Working,
      has_worktree_process: true,
      has_heavy_queue_job: false,
    },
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
    CompositeHeartbeatSignal {
      orca_status: OrcaWorkerStatus::Errored,
      has_worktree_process: true,
      has_heavy_queue_job: true,
    },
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
  assert_eq!(pool.enqueue_local_task(worker(1), k_blocked), Err(DomainError::InvalidStateTransition));

  pool.enqueue_local_task(worker(1), k_queued).expect("ok on w1");
  assert_eq!(pool.enqueue_local_task(worker(2), k_queued), Err(DomainError::DuplicateTaskKey));

  pool.slots[1].state = WorkerSlotState::Faulted;
  let k_queued2 = TaskKey::new(16, 3);
  enqueue_task(&mut pool, k_queued2, vec![issue(1203)], None, vec![], PriorityTier::Normal).expect("enq q2");
  assert_eq!(pool.enqueue_local_task(worker(2), k_queued2), Err(DomainError::InvalidStateTransition));
}
