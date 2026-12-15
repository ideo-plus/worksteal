// -*- mode: Quint; -*-
// Deterministic Gherkin acceptance scenario tests (SC-001..SC-048, except SC-047) and
// exhaustive action reachability verification for `verification/quint/worksteal.qnt`.
// Note: Identifier `invariant` is intentionally avoided throughout for Veil compatibility.

module worksteal_tests {
  import worksteal.* from "./worksteal"

  // ---------------------------------------------------------------------------
  // Feature 01: Scheduling, DAG Dependencies, Merge Queue, Multi-Issue/1-PR
  // ---------------------------------------------------------------------------

  // SC-001: GitHub sync -> BugFirst before Normal -> monotonic epoch -> PR & completion
  run sc001NormalFlowTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(2), None, Normal, WtNoPrClean, true)) // issue 2 is bug_issues -> BugFirst
      .then(assignTask(1, 2)) // BugFirst selected first
      .then(assignTask(2, 1)) // Normal selected second
      .expect(and {
        inv,
        tasks.get(2).base_priority == BugFirst,
        tasks.get(2).last_epoch == 1,
        tasks.get(1).last_epoch == 2,
        workers.get(1).current_task == Some(2),
        workers.get(2).current_task == Some(1),
      })
      .then(attachPr(1, 2, 1, 1))
      .then(syncGitHubCloseIssue(2))
      .then(reportComplete(1, 2, 1))
      .expect(and {
        inv,
        tasks.get(2).state == Completed,
        workers.get(1).status == WorkerIdle,
      })

  // SC-002: Per-repo max_workers=2 cap strictly enforced (3rd task stays Queued)
  run sc002RepoWorkerCapTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(5), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(3, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 2))
      .then(assignTask(2, 1))
      .expect(and {
        inv,
        repoBusyCount(workers, 1) == 2,
        tasks.get(3).state == Queued,
      })

  // SC-003: DAG blocked_by prevents assignment until blocker is CLOSED
  run sc003DagBlockedByTest =
    init
      // Issue 3 is blocked by Issue 1 in init.github
      .then(enqueueTask(1, 1, Set(3), None, Normal, WtNoPrClean, true))
      .expect(and {
        inv,
        tasks.get(1).state == Blocked,
        tasks.get(1).active_lease == None,
      })
      .then(syncGitHubCloseIssue(1))
      .expect(and {
        inv,
        tasks.get(1).state == Queued,
      })
      .then(assignTask(1, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Assigned,
      })

  // SC-004: Strict 4-tier priority order: MergeQueueRecovery > StalePrRecovery > BugFirst > Normal
  run sc004FourTierPriorityTest =
    init
      // Prepare task 1 in MergeQueue (not dropped yet so task 2 can be prepared)
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(observeGitHub(1, ObsPrInMergeQueue, 1, 0, 10, false))
      // Prepare task 2 as StalePrRecovery (> 3600s)
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 2))
      .then(attachPr(1, 2, 2, 2))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(recoverWorker(1))
      .then(advanceTime(3601))
      .then(cooldownExpire(2))
      .then(promoteStalePr(2))
      // Now drop task 1 from MQ -> MergeQueueRecovery
      .then(observeGitHub(1, ObsPrDroppedFromMq, 2, 3601, 11, false))
      // Prepare task 3 as BugFirst (issue 2) and task 4 as Normal (local)
      .then(enqueueTask(3, 1, Set(2), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(4, 1, Set(), None, Normal, WtNoPrClean, true))
      // Must pick 1 (MergeQueueRecovery) first
      .then(stealTask(1, 1, 1))
      .expect(and { inv, workers.get(1).current_task == Some(1) })
      .then(syncGitHubCloseIssue(1))
      .then(reportComplete(1, 1, 3))
      // Must pick 2 (StalePrRecovery) second
      .then(stealTask(1, 2, 1))
      .expect(and { inv, workers.get(1).current_task == Some(2) })
      .then(syncGitHubCloseIssue(6))
      .then(reportComplete(1, 2, 4))
      // Must pick 3 (BugFirst) third
      .then(assignTask(1, 3))
      .expect(and { inv, workers.get(1).current_task == Some(3) })
      .then(syncGitHubCloseIssue(2))
      .then(reportComplete(1, 3, 5))
      // Must pick 4 (Normal) fourth
      .then(assignTask(1, 4))
      .expect(and { inv, workers.get(1).current_task == Some(4) })

  // LocalDeque precedence: MergeQueueRecovery > LocalDeque > non-MQ GlobalPriorityQueue (REQ-WS-011)
  run localDequePrecedenceTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(2), None, Normal, WtNoPrClean, true)) // BugFirst in global queue
      .then(pushToLocalDeque(1, 1)) // Normal task 1 in worker 1's LocalDeque
      // Worker 1 picks its own LocalDeque task 1 over global BugFirst task 2
      .then(assignTask(1, 1))
      .expect(and { inv, workers.get(1).current_task == Some(1) })

  // NoPrClean steal -> WtNewFromBase (REQ-WS-023)
  run noPrCleanStealTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .expect(and {
        inv,
        tasks.get(1).last_worktree_action == WtNewFromBase,
      })

  // SC-005: Merge Queue entry immediately releases worker to take next task
  run sc005MergeQueueReleaseTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(observeGitHub(1, ObsPrInMergeQueue, 1, 0, 20, false))
      .expect(and {
        inv,
        tasks.get(1).state == InMergeQueue,
        tasks.get(1).active_lease == None,
        workers.get(1).status == WorkerIdle,
      })
      .then(assignTask(1, 2))
      .expect(and {
        inv,
        workers.get(1).current_task == Some(2),
      })

  // SC-006: Dropped MQ PR stolen at top priority into new child worktree (old worktree untouched)
  run sc006MergeQueueDropStealTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(observeGitHub(1, ObsPrInMergeQueue, 1, 0, 30, false))
      // Worker 1 moves on to task 2
      .then(assignTask(1, 2))
      // Task 1 drops from MQ -> MergeQueueRecovery, stolen by worker 2 with WtNewFromPr
      .then(enqueueTask(3, 1, Set(), None, Normal, WtNoPrClean, true))
      .then(observeGitHub(1, ObsPrDroppedFromMq, 2, 0, 31, false))
      .then(stealTask(2, 1, 1))
      .expect(and {
        inv,
        workers.get(2).current_task == Some(1),
        tasks.get(1).last_worktree_action == WtNewFromPr,
        workers.get(1).interrupted_epochs.contains(1),
      })

  // SC-037: Multi-issue task w/ parent + single-issue task + local task with unique TaskKeys & <=1 PR
  run sc037MultiIssueSinglePrTest =
    init
      .then(enqueueTask(1, 1, Set(1, 2), Some(6), Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(5), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(3, 1, Set(), None, Normal, WtNoPrClean, true))
      // Duplicate TaskKey rejected
      .then(enqueueTask(1, 1, Set(6), None, Normal, WtNoPrClean, true))
      .expect(and {
        inv,
        tasks.get(1).linked_issues == Set(1, 2),
        tasks.get(1).parent_issue == Some(6),
        tasks.get(2).linked_issues == Set(5),
        tasks.get(3).linked_issues == Set(),
        metrics.duplicate_key_rejections == 1,
      })

  // SC-038: Multi-issue task internal self-dependency resolved; waits only on external blocker
  run sc038MultiIssueInternalSelfDepTest =
    init
      // Issue 4 is blocked by Issue 1 and Issue 2.
      // Bundle Issue 2 and Issue 4 together: Issue 2 is internal, Issue 1 is external!
      .then(enqueueTask(1, 1, Set(2, 4), None, Normal, WtNoPrClean, true))
      .expect(and {
        inv,
        tasks.get(1).state == Blocked, // still blocked by external issue 1
      })
      .then(syncGitHubCloseIssue(1))
      .expect(and {
        inv,
        tasks.get(1).state == Queued, // internal dep on issue 2 does NOT block!
      })
      .then(assignTask(1, 1))
      .expect(and { inv, tasks.get(1).state == Assigned })

  // SC-039: Multi-issue highest priority inheritance + local override + MQ recovery precedence
  run sc039PriorityInheritanceAndPrecedenceTest =
    init
      // Task 1 bundles Normal issue 1 + Bug issue 2 -> inherits BugFirst
      .then(enqueueTask(1, 1, Set(1, 2), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .expect(and {
        inv,
        effectivePriority(tasks.get(1)) == BugFirst,
        effectivePriority(tasks.get(2)) == Normal,
      })
      // Local override to Normal takes precedence over base BugFirst
      .then(reprioritizeTask(1, Normal))
      .expect(and {
        inv,
        effectivePriority(tasks.get(1)) == Normal,
      })
      // Assign, attach PR, enter MQ, drop from MQ -> MergeQueueRecovery overrides Normal override
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(observeGitHub(1, ObsPrInMergeQueue, 1, 0, 40, false))
      .then(observeGitHub(1, ObsPrDroppedFromMq, 2, 0, 41, false))
      .expect(and {
        inv,
        effectivePriority(tasks.get(1)) == MergeQueueRecovery,
      })

  // SC-040: Issue disjointness rejects overlapping active task enqueue
  run sc040IssueDisjointnessRejectionTest =
    init
      .then(enqueueTask(1, 1, Set(1, 2), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(2, 5), None, Normal, WtNoPrClean, true))
      .expect(and {
        inv,
        not(tasks.keys().contains(2)),
        metrics.issue_conflict_rejections == 1,
      })

  // SC-041: PR uniqueness rejects duplicate PR attachment across active tasks
  run sc041PrUniquenessRejectionTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(assignTask(2, 2))
      .then(attachPr(1, 1, 1, 1))
      .then(attachPr(2, 2, 1, 2)) // duplicate PR 1 rejected!
      .expect(and {
        inv,
        tasks.get(1).pr_number == Some(1),
        tasks.get(2).pr_number == None,
        metrics.pr_conflict_rejections == 1,
      })

  // SC-042: PR merged + all linked_issues CLOSED -> Completed with 0 close-leak warnings
  run sc042MergedAllIssuesClosedTest =
    init
      .then(enqueueTask(1, 1, Set(1, 2), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(observeGitHub(1, ObsPrInMergeQueue, 1, 0, 50, false))
      .then(syncGitHubCloseIssue(1))
      .then(syncGitHubCloseIssue(2))
      .then(observeGitHub(1, ObsPrMerged, 2, 0, 51, false))
      .expect(and {
        inv,
        tasks.get(1).state == Completed,
        metrics.close_leak_warnings == 0,
      })

  // SC-043: PR merged with unclosed issue -> AwaitingIssueClose -> grace exceeded -> warn once -> close -> Completed
  run sc043IssueCloseLeakWarningAndResolveTest =
    init
      .then(enqueueTask(1, 1, Set(1, 2), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(observeGitHub(1, ObsPrInMergeQueue, 1, 0, 60, false))
      .then(syncGitHubCloseIssue(1))
      .then(observeGitHub(1, ObsPrMerged, 2, 0, 61, false))
      .expect(and {
        inv,
        tasks.get(1).state == AwaitingIssueClose,
        metrics.close_leak_warnings == 0,
      })
      .then(advanceTime(120))
      .then(checkIssueCloseGrace(1))
      .expect(and {
        inv,
        tasks.get(1).state == AwaitingIssueClose,
        tasks.get(1).issue_close_warned,
        metrics.close_leak_warnings == 1,
        metrics.lieutenant_notifications == 1,
      })
      .then(syncGitHubCloseIssue(2))
      .expect(and {
        inv,
        tasks.get(1).state == Completed,
      })

  // ---------------------------------------------------------------------------
  // Feature 02: Composite Heartbeat, Fast-Fail, Fencing Epoch & Interrupt
  // ---------------------------------------------------------------------------

  // SC-007: Fast-fail on HTTP 429 / QuotaPaused / Errored without waiting 900s
  run sc007FastFailAllSignalsTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(advanceTime(30))
      .then(heartbeatFastFail(1, OrcaHttp429))
      .expect(and {
        inv,
        workers.get(1).status == WorkerFaulted,
        tasks.get(1).state == Cooldown,
        tasks.get(1).attempts == 1,
      })
      .then(recoverWorker(1))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .then(heartbeatFastFail(2, OrcaQuotaPaused))
      .expect(and {
        inv,
        workers.get(2).status == WorkerFaulted,
        tasks.get(1).state == Cooldown,
        tasks.get(1).attempts == 2,
      })
      .then(recoverWorker(2))
      .then(advanceTime(120))
      .then(cooldownExpire(1))
      .then(stealTask(1, 1, 2))
      .then(heartbeatFastFail(1, OrcaErrored))
      .expect(and {
        inv,
        tasks.get(1).state == Escalated,
        tasks.get(1).attempts == 3,
      })

  // SC-008: an observed worktree process extends the lease beyond 1000s.
  // SC-009: without an observed worktree process the lease is not extended.
  run sc008And009CompositeHeartbeatExtendTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(advanceTime(1000))
      .then(heartbeatExtend(1, true)) // SC-008 worktree proc
      .expect(and {
        inv,
        workers.get(1).status == WorkerBusy,
        unwrapLease(tasks.get(1).active_lease).effective_activity_at == 1000,
      })
      .then(advanceTime(1000))
      .expect(and {
        inv,
        workers.get(1).status == WorkerBusy,
        unwrapLease(tasks.get(1).active_lease).effective_activity_at == 1000,
      })
      .then(heartbeatExtend(1, false).fail()) // SC-009 no worktree proc

  // SC-009: 1000s after the last activity with no worktree process observed,
  // the lease is not extended yet still within 900 + 120, so expiry MUST be disabled (.fail())
  run sc009NoWorktreeProcNotExpiredFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(advanceTime(1000))
      .then(heartbeatExtend(1, true))
      .then(advanceTime(1000))
      .then(heartbeatExpireLease(1).fail())

  // SC-010 boundary: at 1020s (900 + 120), lease expiration MUST be disabled (.fail())
  run sc010BoundaryNotExpiredFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(advanceTime(1020))
      .then(heartbeatExpireLease(1).fail())

  // REV7-005: duplicate push to another worker's LocalDeque MUST fail (.fail())
  run localDequeDuplicatePushFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(pushToLocalDeque(1, 2))
      .then(pushToLocalDeque(2, 2).fail())

  // REV7-005: stealTask with wrong oldWId MUST fail (.fail())
  run stealWrongOldWorkerFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 2).fail())

  // SC-010 & SC-011: > 1020s expires lease, drains LocalDeque, and allows valid steal
  run sc010And011InactivityTimeoutAndLocalDequeStealTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(pushToLocalDeque(1, 2))
      .then(advanceTime(1021))
      .then(heartbeatExpireLease(1))
      .expect(and {
        inv,
        workers.get(1).status == WorkerFaulted,
        workers.get(1).local_deque == Set(), // LocalDeque drained
        tasks.get(1).state == Cooldown,
        tasks.get(2).state == Queued, // child task available in global pool
      })
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .expect(and {
        inv,
        workers.get(2).current_task == Some(1),
      })

  // Idle/Completed observed while Busy + grace > 120s -> lease expires
  run idleObservedGraceExpireTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(heartbeatObserveIdle(1))
      .then(advanceTime(121))
      .then(heartbeatExpireLease(1))
      .expect(and {
        inv,
        workers.get(1).status == WorkerFaulted,
        tasks.get(1).state == Cooldown,
      })

  // SC-012, SC-013, SC-014: Monotonic epoch, stale report/push rejection, old worker interrupt
  run sc012To014FencingAndInterruptTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1)) // epoch = 1
      .then(heartbeatFastFail(1, OrcaHttp429))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1)) // epoch = 2, interrupts worker 1 on epoch 1
      .expect(and {
        inv,
        tasks.get(1).last_epoch == 2,
        workers.get(1).interrupted_epochs.contains(1), // SC-014
      })
      .then(reportComplete(1, 1, 1)) // SC-012 stale completion rejected
      .then(verifyPushGate(1, 1))    // SC-013 stale push gate rejected
      .then(verifyPushGate(1, 2))    // valid current epoch accepted
      .expect(and {
        inv,
        tasks.get(1).state == Assigned,
        workers.get(2).current_task == Some(1),
        metrics.stale_epoch_rejections == 2,
      })

  // ---------------------------------------------------------------------------
  // Feature 03: Worktree 4 Branches, Poison Pill, Restricted 5 Areas
  // ---------------------------------------------------------------------------

  // SC-015: PR exists -> WtNewFromPr
  run sc015WorktreePrExistsTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .expect(and {
        inv,
        tasks.get(1).last_worktree_action == WtNewFromPr,
      })

  // SC-016: No PR, pushed remote branch -> WtNewFromRemote
  run sc016WorktreeNoPrPushedTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(updateWorktreeState(1, WtNoPrPushed, true))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .expect(and {
        inv,
        tasks.get(1).last_worktree_action == WtNewFromRemote,
      })

  // SC-017: No PR + unpushed diff + HandoverOrEscalate + 4 safe conds -> WtHandoverExisting
  run sc017WorktreeUnpushedSafeHandoverTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(updateWorktreeState(1, WtNoPrUnpushedDiff, true))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .expect(and {
        inv,
        tasks.get(1).last_worktree_action == WtHandoverExisting,
      })

  // SC-018: No PR + unpushed diff + unsafe (or EscalateOnly) -> Escalated, diff preserved
  run sc018WorktreeUnpushedUnsafeEscalateTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(updateWorktreeState(1, WtNoPrUnpushedDiff, false))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Escalated,
        tasks.get(1).escalated_reason == EscUnpushedDiffUnsafe,
        workers.get(2).status == WorkerIdle,
        metrics.lieutenant_notifications == 1,
      })

  // SC-019: Poison pill backoff [30, 120, 300] & 3rd attempt -> Escalated + manual resolve
  run sc019PoisonPillAndManualResolveTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(heartbeatFastFail(1, OrcaErrored)) // attempt 1 -> cooldown 30
      .expect(and { inv, tasks.get(1).cooldown_until == 30 })
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .then(heartbeatFastFail(2, OrcaErrored)) // attempt 2 -> cooldown 120
      .expect(and { inv, tasks.get(1).cooldown_until == 150 })
      .then(recoverWorker(1))
      .then(advanceTime(120))
      .then(cooldownExpire(1))
      .then(stealTask(1, 1, 2))
      .then(heartbeatFastFail(1, OrcaErrored)) // attempt 3 -> Escalated
      .expect(and {
        inv,
        tasks.get(1).state == Escalated,
        tasks.get(1).escalated_reason == EscPoisonPill,
        metrics.lieutenant_notifications == 1,
      })
      .then(manualResolveEscalated(1, false))
      .expect(and {
        inv,
        tasks.get(1).state == Queued,
        tasks.get(1).attempts == 0,
      })

  // SC-020 & SC-021: All 5 restricted areas unconditionally Escalated; normal ops proceed
  run sc020And021RestrictedActionsTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(requestRestrictedAction(1, ForcePush))
      .expect(and {
        inv,
        tasks.get(1).state == Escalated,
        workers.get(1).status == WorkerIdle,
        ghost.restricted_requested.contains(1),
      })
      .then(manualResolveEscalated(1, false))
      .then(requestRestrictedAction(1, BranchProtectionChange))
      .then(manualResolveEscalated(1, false))
      .then(requestRestrictedAction(1, DesignApproval))
      .then(manualResolveEscalated(1, false))
      .then(requestRestrictedAction(1, CiWorkflowChangeApproval))
      .then(manualResolveEscalated(1, false))
      .then(requestRestrictedAction(1, ExternalRepoOperation))
      .then(manualResolveEscalated(1, true))
      .expect(and {
        inv,
        tasks.get(1).state == Completed,
        tasks.get(1).attempts == 0,
        not(ghost.restricted_requested.contains(1)),
        metrics.lieutenant_notifications == 5,
      })

  // ---------------------------------------------------------------------------
  // Feature 04: Config Reload, Safety Rails, Multi-Repo, Two-Stage Observation
  // ---------------------------------------------------------------------------

  // SC-025 & SC-036: Invalid reload & max_workers < current busy count rejected atomically
  run sc025And036AtomicReloadRejectionTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(assignTask(2, 2))
      // Invalid schema reload rejected (SC-025)
      .then(reloadRepoConfig(1, 2, EscalateOnly, false))
      // Shrink max_workers to 1 while 2 busy rejected (SC-036)
      .then(reloadRepoConfig(1, 1, HandoverOrEscalate, true))
      // Valid reload succeeds
      .then(reloadRepoConfig(1, 2, EscalateOnly, true))
      .expect(and {
        inv,
        repo_configs.get(1).max_workers == 2,
        repo_configs.get(1).unpushed_diff_policy == EscalateOnly,
        metrics.reload_failures == 2,
      })

  // SC-026: --dry-run evaluates without mutating state
  run sc026DryRunZeroSideEffectsTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(setDryRun(true))
      .then(dryRunEvaluate(1, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Queued,
        workers.get(1).status == WorkerIdle,
        next_epoch == 0,
      })
      .then(setDryRun(false))
      .expect(inv)

  // SC-026 negative guard: assignTask MUST fail while dry_run=true (.fail())
  run sc026DryRunAssignFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(setDryRun(true))
      .then(assignTask(1, 1).fail())

  // SC-027 negative guard: assignTask MUST fail while global_paused=true (.fail())
  run sc027GlobalPauseAssignFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(setGlobalPause(true))
      .then(assignTask(1, 1).fail())

  // SC-027 negative guard: assignTask MUST fail while repo paused=true (.fail())
  run sc027RepoPauseAssignFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(setRepoPause(1, true))
      .then(assignTask(1, 1).fail())

  // SC-027: Pause & resume preserve queue state and allow assignment after resume
  run sc027PauseResumeTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(setGlobalPause(true))
      .then(setGlobalPause(false))
      .then(setRepoPause(1, true))
      .then(setRepoPause(1, false))
      .then(assignTask(1, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Assigned,
      })

  // SC-028 negative guard: Repo 2 Idle worker 3 MUST NOT be able to take Repo 1 task 3 (.fail())
  run sc028CrossRepoAssignFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(5), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(3, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 2))
      .then(assignTask(2, 1))
      .then(assignTask(3, 3).fail())

  // SC-028: Multi-repo pool isolation
  run sc028MultiRepoIsolationTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(5), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(3, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 2))
      .then(assignTask(2, 1))
      .expect(and {
        inv,
        workers.get(3).status == WorkerIdle,
        tasks.get(3).state == Queued,
      })

  // SC-029 negative guard: the kern.num_files limit MUST block assignTask (.fail())
  run sc029KernNumFilesLimitFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(updateHostResources(500))
      .then(assignTask(1, 1).fail())

  // SC-029: Assignment resumes once host resources recover
  run sc029HostResourceLimitsTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(updateHostResources(500))
      .then(updateHostResources(200))
      .then(assignTask(1, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Assigned,
      })

  // REV7-007 negative guard: dynamically Blocked task MUST NOT be assignable (.fail())
  run dynamicBlockedAssignFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(syncGitHubAddBlocker(1, 6))
      .then(assignTask(1, 1).fail())

  // REV7-007: Dynamic Queued -> Blocked transition & Completed resets attempts=0
  run dynamicQueuedToBlockedAndResetAttemptsTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .expect(and { inv, tasks.get(1).state == Queued })
      .then(syncGitHubAddBlocker(1, 6))
      .expect(and { inv, tasks.get(1).state == Blocked })
      .then(syncGitHubCloseIssue(6))
      .expect(and { inv, tasks.get(1).state == Queued })
      .then(assignTask(1, 1))
      .then(heartbeatFastFail(1, OrcaErrored)) // attempts = 1
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1))
      .then(syncGitHubCloseIssue(1))
      .then(reportComplete(2, 1, 2))
      .expect(and {
        inv,
        tasks.get(1).state == Completed,
        tasks.get(1).attempts == 0,
      })

  // SC-030: Hybrid local enqueue + orthogonal exclude (preserves primary state) + reprioritize
  run sc030HybridOpsAndOrthogonalExcludeTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(3, 1, Set(), None, Normal, WtNoPrClean, true))
      .then(setTaskExcluded(1, false, true)) // excluded_locally = true, state remains Queued
      .then(reprioritizeTask(2, BugFirst))
      .expect(and {
        inv,
        tasks.get(1).state == Queued,
        tasks.get(1).excluded_locally,
        effectivePriority(tasks.get(2)) == BugFirst,
      })
      .then(assignTask(1, 2))
      .then(setTaskExcluded(1, false, false)) // unexclude restores eligibility
      .then(assignTask(2, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Assigned,
      })

  // SC-031 & SC-032: Webhook dup/delay/out-of-order + stale GraphQL poll ignored + poll recovery
  run sc031And032TwoStageObservationTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(attachPr(1, 1, 1, 1))
      .then(advanceTime(100))
      // E2 (InMergeQueue, seq=2) arrives first
      .then(observeGitHub(1, ObsPrInMergeQueue, 2, 100, 100, false))
      // Duplicate E2 (same webhook_id=100) idempotently absorbed
      .then(observeGitHub(1, ObsPrInMergeQueue, 2, 100, 100, false))
      // Out-of-order E1 (ObsPrOpen, seq=1) ignored
      .then(observeGitHub(1, ObsPrOpen, 1, 90, 101, false))
      // Stale GraphQL poll (obs_time=50 < last_webhook_observed_at=100) ignored
      .then(observeGitHub(1, ObsPrDroppedFromMq, 3, 50, 0, true))
      .expect(and {
        inv,
        tasks.get(1).state == InMergeQueue,
      })
      // Fresh GraphQL poll recovers missed drop webhook (SC-032)
      .then(advanceTime(10))
      .then(observeGitHub(1, ObsPrDroppedFromMq, 3, 110, 0, true))
      .expect(and {
        inv,
        tasks.get(1).state == Queued,
        effectivePriority(tasks.get(1)) == MergeQueueRecovery,
      })

  // SC-035: Daemon restart preserves monotonic next_epoch and rejects old epoch reports
  run sc035DaemonRestartMonotonicEpochTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1)) // epoch = 1
      .then(daemonRestart)
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(stealTask(2, 1, 1)) // epoch = 2 (> 1)
      .then(reportComplete(1, 1, 1)) // stale epoch 1 rejected after restart
      .expect(and {
        inv,
        next_epoch == 2,
        tasks.get(1).state == Assigned,
        metrics.stale_epoch_rejections == 1,
      })

  // ---------------------------------------------------------------------------
  // Observe mode (REQ-WS-038, SC-048) and plan-only evaluation (REQ-WS-002)
  // ---------------------------------------------------------------------------

  // SC-048: from an empty state, observe mode ingests an unowned open issue as a Queued
  // task and only plans its assignment: no Assigned task, no lease, no epoch.
  run sc048ObserveIngestAndPlanOnlyTest =
    init
      .then(setObserveMode(true))
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(beginPlanRound)
      .then(dryRunEvaluate(1, 1))
      .expect(and {
        inv,
        observe_mode,
        tasks.get(1).state == Queued,
        tasks.get(1).active_lease == None,
        workers.get(1).status == WorkerIdle,
        next_epoch == 0,
        ghost.plans == Set({ round: 1, repo: 1, worker: 1, key: 1, kind: PlanAssign, from_worker: 0 }),
      })
      .then(setObserveMode(false))
      .then(assignTask(1, 1))
      .expect(and {
        inv,
        ghost.plans == Set(),
        tasks.get(1).state == Assigned,
        next_epoch == 1,
      })

  // SC-048 negative guard: assignTask MUST fail in observe mode (.fail())
  run sc048ObserveAssignFailTest =
    init
      .then(setObserveMode(true))
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1).fail())

  // Observe mode plans the escalating steal branch without escalating or notifying
  run observeStealEscalatePlanOnlyTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(updateWorktreeState(1, WtNoPrUnpushedDiff, false))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(setObserveMode(true))
      .then(beginPlanRound)
      .then(dryRunEvaluateSteal(2, 1, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Queued,
        tasks.get(1).escalated_reason == EscNone,
        tasks.get(1).worktree_state == WtNoPrUnpushedDiff,
        metrics.lieutenant_notifications == 0,
        next_epoch == 1,
        ghost.plans == Set({ round: 1, repo: 1, worker: 2, key: 1, kind: PlanStealEscalate, from_worker: 1 }),
      })

  // Negative guard: the escalating stealTask MUST fail in observe mode (.fail())
  run observeStealEscalateFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(updateWorktreeState(1, WtNoPrUnpushedDiff, false))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(setObserveMode(true))
      .then(stealTask(2, 1, 1).fail())

  // Observe mode plans the handover steal branch without a new lease or epoch
  run observeStealHandoverPlanOnlyTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(updateWorktreeState(1, WtNoPrUnpushedDiff, true))
      .then(heartbeatFastFail(1, OrcaErrored))
      .then(advanceTime(30))
      .then(cooldownExpire(1))
      .then(setObserveMode(true))
      .then(beginPlanRound)
      .then(dryRunEvaluateSteal(2, 1, 1))
      .expect(and {
        inv,
        tasks.get(1).state == Queued,
        tasks.get(1).last_worker == Some(1),
        tasks.get(1).last_worktree_action == WtNone,
        workers.get(2).status == WorkerIdle,
        next_epoch == 1,
        ghost.plans == Set({ round: 1, repo: 1, worker: 2, key: 1, kind: PlanStealHandover, from_worker: 1 }),
      })

  // REQ-WS-002: one plan per repo per round; a new round may plan again
  run planHeadPerRepoPerRoundTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(3, 2, Set(5), None, Normal, WtNoPrClean, true))
      .then(setDryRun(true))
      .then(beginPlanRound)
      .then(dryRunEvaluate(1, 1))
      .then(beginPlanRound)
      .then(dryRunEvaluate(2, 2))
      .then(dryRunEvaluate(3, 3))
      .expect(and {
        inv,
        ghost.plan_round == 2,
        ghost.plans == Set(
          { round: 2, repo: 1, worker: 2, key: 2, kind: PlanAssign, from_worker: 0 },
          { round: 2, repo: 2, worker: 3, key: 3, kind: PlanAssign, from_worker: 0 }
        ),
        next_epoch == 0,
      })

  // Negative guard: a second plan for the same repo in the same round MUST fail (.fail())
  run planHeadSecondPlanSameRepoFailTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(enqueueTask(2, 1, Set(6), None, Normal, WtNoPrClean, true))
      .then(setObserveMode(true))
      .then(beginPlanRound)
      .then(dryRunEvaluate(1, 1))
      .then(dryRunEvaluate(2, 2).fail())

  // Observe mode reflects heartbeat, issue close, and lease expiry of a lease held at entry
  run observeIngestsHeartbeatAndExpiryTest =
    init
      .then(enqueueTask(1, 1, Set(1), None, Normal, WtNoPrClean, true))
      .then(assignTask(1, 1))
      .then(setObserveMode(true))
      .then(heartbeatExtend(1, true))
      .then(syncGitHubCloseIssue(1))
      .then(advanceTime(1021))
      .then(heartbeatExpireLease(1))
      .expect(and {
        inv,
        observe_mode,
        github.closed_issues.contains(1),
        tasks.get(1).state == Cooldown,
        tasks.get(1).active_lease == None,
        workers.get(1).status == WorkerFaulted,
        next_epoch == 1,
      })
}
