// -*- mode: Quint; -*-
// Bounded finite-state verification module for `worksteal` (TLC exhaustive BFS,
// temporal liveness, deep-step Apalache, and Veil backend verification).
// Uses scaled finite bounds (MAX_EPOCH=3, MAX_TIME=3, max_attempts=2, 2 tasks, 2 workers)
// while preserving the exact core safety invariants and transitions of `worksteal.qnt`.
// Note: Identifier `invariant` is intentionally avoided throughout for Veil compatibility.

module worksteal_bounded {
  type WorkerId = int
  type TaskKey = int
  type IssueId = int
  type PrId = int
  type Epoch = int
  type Time = int

  type TaskState =
    | Blocked
    | Queued
    | Assigned
    | Cooldown
    | InMergeQueue
    | AwaitingIssueClose
    | Completed
    | Escalated

  type WorkerStatus =
    | WorkerIdle
    | WorkerBusy
    | WorkerFaulted

  type WorktreeState =
    | WtPrExists
    | WtNoPrUnpushedDiff
    | WtNoPrClean

  type WorktreeAction =
    | WtNone
    | WtNewFromPr
    | WtHandoverExisting
    | WtNewFromBase

  type EscalationReason =
    | EscNone
    | EscPoisonPill
    | EscRestrictedAction
    | EscUnpushedDiffUnsafe

  type Task = {
    key: TaskKey,
    issue: IssueId,
    pr: PrId,                // 0 = None, >0 = Some(pr)
    state: TaskState,
    excluded: bool,
    lease_worker: WorkerId,  // 0 = None
    lease_epoch: Epoch,      // 0 = None
    last_worker: WorkerId,   // 0 = None
    last_epoch: Epoch,
    attempts: int,
    cooldown_until: Time,
    merged_at: Time,         // -1 = None
    issue_close_warned: bool,
    wt_state: WorktreeState,
    wt_safe4: bool,
    wt_action: WorktreeAction,
    last_wh_at: Time,
    esc_reason: EscalationReason,
  }

  type Worker = {
    id: WorkerId,
    status: WorkerStatus,
    current_task: TaskKey,   // 0 = None
  }

  type AcceptedOp = {
    key: TaskKey,
    sub_ep: Epoch,
    lease_ep: Epoch,
  }

  type DispatchSnap = {
    was_paused: bool,
    was_dry_run: bool,
    host_ok: bool,
  }

  pure val WORKERS: Set[WorkerId] = Set(1, 2)
  pure val TASK_KEYS: Set[TaskKey] = Set(1, 2)
  pure val ISSUES: Set[IssueId] = Set(1, 2)
  pure val PRS: Set[PrId] = Set(1, 2)

  pure val MAX_WORKERS: int = 2
  pure val MAX_ATTEMPTS: int = 2
  pure val MAX_EPOCH: int = 3
  pure val MAX_TIME: int = 3

  // Issue 2 is blocked by Issue 1 initially
  pure def isBlockedIssue(i: IssueId, closed: Set[IssueId]): bool =
    i == 2 and not(closed.contains(1))

  pure def busyCount(ws: WorkerId -> Worker): int =
    WORKERS.filter(w => ws.get(w).status == WorkerBusy).size()

  pure def isExecutable(t: Task, closed: Set[IssueId]): bool = and {
    t.state == Queued,
    not(t.excluded),
    not(isBlockedIssue(t.issue, closed)),
    t.attempts < MAX_ATTEMPTS,
  }

  var tasks: TaskKey -> Task
  var workers: WorkerId -> Worker
  var closed_issues: Set[IssueId]
  var paused: bool
  var dry_run: bool
  var host_ok: bool
  var next_epoch: Epoch
  var now: Time
  var accepted_ops: Set[AcceptedOp]
  var restricted_req: Set[TaskKey]
  var dispatch_snaps: Set[DispatchSnap]
  var stale_poll_dropped: bool

  action init: bool = all {
    tasks' = Map(),
    workers' = WORKERS.mapBy(w => {
      id: w,
      status: WorkerIdle,
      current_task: 0,
    }),
    closed_issues' = Set(),
    paused' = false,
    dry_run' = false,
    host_ok' = true,
    next_epoch' = 0,
    now' = 0,
    accepted_ops' = Set(),
    restricted_req' = Set(),
    dispatch_snaps' = Set(),
    stale_poll_dropped' = false,
  }

  action enqueue(k: TaskKey, issue: IssueId, wt: WorktreeState, safe4: bool): bool = all {
    TASK_KEYS.contains(k),
    ISSUES.contains(issue),
    not(tasks.keys().contains(k)),
    // Issue disjointness across active tasks
    tasks.keys().forall(ok => tasks.get(ok).state == Completed or tasks.get(ok).issue != issue),
    tasks' = tasks.put(k, {
      key: k,
      issue: issue,
      pr: 0,
      state: if (isBlockedIssue(issue, closed_issues)) Blocked else Queued,
      excluded: false,
      lease_worker: 0,
      lease_epoch: 0,
      last_worker: 0,
      last_epoch: 0,
      attempts: 0,
      cooldown_until: 0,
      merged_at: -1,
      issue_close_warned: false,
      wt_state: wt,
      wt_safe4: safe4,
      wt_action: WtNone,
      last_wh_at: 0,
      esc_reason: EscNone,
    }),
    workers' = workers,
    closed_issues' = closed_issues,
    paused' = paused,
    dry_run' = dry_run,
    host_ok' = host_ok,
    next_epoch' = next_epoch,
    now' = now,
    accepted_ops' = accepted_ops,
    restricted_req' = restricted_req,
    dispatch_snaps' = dispatch_snaps,
    stale_poll_dropped' = stale_poll_dropped,
  }

  action closeIssue(i: IssueId): bool = all {
    ISSUES.contains(i),
    not(closed_issues.contains(i)),
    {
      val newClosed = closed_issues.union(Set(i))
      all {
        closed_issues' = newClosed,
        tasks' = tasks.keys().mapBy(k => {
          val t = tasks.get(k)
          if (t.state == Blocked and not(isBlockedIssue(t.issue, newClosed)))
            { ...t, state: Queued }
          else if (t.state == AwaitingIssueClose and newClosed.contains(t.issue))
            { ...t, state: Completed, attempts: 0 }
          else
            t
        }),
        workers' = workers,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action assignTask(wId: WorkerId, k: TaskKey): bool = all {
    WORKERS.contains(wId),
    tasks.keys().contains(k),
    not(paused),
    not(dry_run),
    host_ok,
    next_epoch < MAX_EPOCH,
    busyCount(workers) < MAX_WORKERS,
    workers.get(wId).status == WorkerIdle,
    {
      val t = tasks.get(k)
      val newEp = next_epoch + 1
      all {
        t.last_epoch == 0,
        isExecutable(t, closed_issues),
        next_epoch' = newEp,
        tasks' = tasks.put(k, {
          ...t,
          state: Assigned,
          lease_worker: wId,
          lease_epoch: newEp,
          last_worker: wId,
          last_epoch: newEp,
        }),
        workers' = workers.put(wId, {
          ...workers.get(wId),
          status: WorkerBusy,
          current_task: k,
        }),
        dispatch_snaps' = dispatch_snaps.union(Set({
          was_paused: paused,
          was_dry_run: dry_run,
          host_ok: host_ok,
        })),
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action attachPr(wId: WorkerId, k: TaskKey, pr: PrId): bool = all {
    WORKERS.contains(wId),
    tasks.keys().contains(k),
    PRS.contains(pr),
    {
      val t = tasks.get(k)
      all {
        t.state == Assigned,
        t.lease_worker == wId,
        t.lease_epoch > 0,
        t.pr == 0,
        // PR uniqueness across active tasks
        tasks.keys().forall(ok => ok == k or tasks.get(ok).state == Completed or tasks.get(ok).pr != pr),
        tasks' = tasks.put(k, {
          ...t,
          pr: pr,
          wt_state: WtPrExists,
          wt_action: WtNone,
        }),
        accepted_ops' = accepted_ops.union(Set({
          key: k,
          sub_ep: t.lease_epoch,
          lease_ep: t.lease_epoch,
        })),
        workers' = workers,
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action enterMergeQueue(k: TaskKey): bool = all {
    tasks.keys().contains(k),
    {
      val t = tasks.get(k)
      all {
        t.state == Assigned,
        t.pr > 0,
        tasks' = tasks.put(k, {
          ...t,
          state: InMergeQueue,
          lease_worker: 0,
          lease_epoch: 0,
          last_wh_at: now,
        }),
        workers' = workers.put(t.lease_worker, {
          ...workers.get(t.lease_worker),
          status: WorkerIdle,
          current_task: 0,
        }),
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action dropFromMergeQueue(k: TaskKey): bool = all {
    tasks.keys().contains(k),
    {
      val t = tasks.get(k)
      val nextAtt = t.attempts + 1
      val hitLimit = nextAtt >= MAX_ATTEMPTS
      all {
        t.state == InMergeQueue,
        tasks' = tasks.put(k, {
          ...t,
          state: if (hitLimit) Escalated else Queued,
          attempts: nextAtt,
          esc_reason: if (hitLimit) EscPoisonPill else t.esc_reason,
        }),
        workers' = workers,
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action stalePollDrop(k: TaskKey): bool = all {
    tasks.keys().contains(k),
    tasks.get(k).last_wh_at > 0,
    stale_poll_dropped' = true,
    tasks' = tasks,
    workers' = workers,
    closed_issues' = closed_issues,
    paused' = paused,
    dry_run' = dry_run,
    host_ok' = host_ok,
    next_epoch' = next_epoch,
    now' = now,
    accepted_ops' = accepted_ops,
    restricted_req' = restricted_req,
    dispatch_snaps' = dispatch_snaps,
  }

  action fastFail(wId: WorkerId): bool = all {
    WORKERS.contains(wId),
    workers.get(wId).status == WorkerBusy,
    {
      val k = workers.get(wId).current_task
      val t = tasks.get(k)
      val nextAtt = t.attempts + 1
      val hitLimit = nextAtt >= MAX_ATTEMPTS
      all {
        workers' = workers.put(wId, {
          ...workers.get(wId),
          status: WorkerFaulted,
          current_task: 0,
        }),
        tasks' = tasks.put(k, {
          ...t,
          state: if (hitLimit) Escalated else Cooldown,
          lease_worker: 0,
          lease_epoch: 0,
          attempts: nextAtt,
          cooldown_until: if (hitLimit) 0 else now + 1,
          esc_reason: if (hitLimit) EscPoisonPill else t.esc_reason,
        }),
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action cooldownExpire(k: TaskKey): bool = all {
    tasks.keys().contains(k),
    {
      val t = tasks.get(k)
      all {
        t.state == Cooldown,
        now >= t.cooldown_until,
        tasks' = tasks.put(k, {
          ...t,
          state: if (isBlockedIssue(t.issue, closed_issues)) Blocked else Queued,
        }),
        workers' = workers,
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action steal(newWId: WorkerId, k: TaskKey): bool = all {
    WORKERS.contains(newWId),
    tasks.keys().contains(k),
    not(paused),
    not(dry_run),
    host_ok,
    next_epoch < MAX_EPOCH,
    busyCount(workers) < MAX_WORKERS,
    workers.get(newWId).status == WorkerIdle,
    {
      val t = tasks.get(k)
      val unsafeUnpushed = t.wt_state == WtNoPrUnpushedDiff and not(t.wt_safe4)
      val wtAct =
        if (t.wt_state == WtPrExists) WtNewFromPr
        else if (t.wt_state == WtNoPrUnpushedDiff) WtHandoverExisting
        else WtNewFromBase
      all {
        t.last_epoch > 0,
        isExecutable(t, closed_issues),
        if (unsafeUnpushed) all {
          tasks' = tasks.put(k, {
            ...t,
            state: Escalated,
            lease_worker: 0,
            lease_epoch: 0,
            esc_reason: EscUnpushedDiffUnsafe,
          }),
          workers' = workers,
          next_epoch' = next_epoch,
          dispatch_snaps' = dispatch_snaps,
        } else {
          val newEp = next_epoch + 1
          all {
            next_epoch' = newEp,
            tasks' = tasks.put(k, {
              ...t,
              state: Assigned,
              lease_worker: newWId,
              lease_epoch: newEp,
              last_worker: newWId,
              last_epoch: newEp,
              wt_action: wtAct,
            }),
            workers' = workers.put(newWId, {
              ...workers.get(newWId),
              status: WorkerBusy,
              current_task: k,
            }),
            dispatch_snaps' = dispatch_snaps.union(Set({
              was_paused: paused,
              was_dry_run: dry_run,
              host_ok: host_ok,
            })),
          }
        },
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action mergePr(k: TaskKey): bool = all {
    tasks.keys().contains(k),
    {
      val t = tasks.get(k)
      val isComp = closed_issues.contains(t.issue)
      all {
        t.state == InMergeQueue or t.state == Assigned,
        tasks' = tasks.put(k, {
          ...t,
          state: if (isComp) Completed else AwaitingIssueClose,
          lease_worker: 0,
          lease_epoch: 0,
          merged_at: now,
          attempts: if (isComp) 0 else t.attempts,
        }),
        workers' =
          if (t.lease_worker > 0)
            workers.put(t.lease_worker, {
              ...workers.get(t.lease_worker),
              status: WorkerIdle,
              current_task: 0,
            })
          else
            workers,
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action warnIssueCloseLeak(k: TaskKey): bool = all {
    tasks.keys().contains(k),
    {
      val t = tasks.get(k)
      all {
        t.state == AwaitingIssueClose,
        not(t.issue_close_warned),
        not(closed_issues.contains(t.issue)),
        t.merged_at >= 0,
        now - t.merged_at >= 1,
        tasks' = tasks.put(k, { ...t, issue_close_warned: true }),
        workers' = workers,
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        restricted_req' = restricted_req,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action requestRestricted(k: TaskKey): bool = all {
    tasks.keys().contains(k),
    {
      val t = tasks.get(k)
      all {
        t.state != Completed,
        t.state != Escalated,
        tasks' = tasks.put(k, {
          ...t,
          state: Escalated,
          lease_worker: 0,
          lease_epoch: 0,
          esc_reason: EscRestrictedAction,
        }),
        workers' =
          if (t.lease_worker > 0)
            workers.put(t.lease_worker, {
              ...workers.get(t.lease_worker),
              status: WorkerIdle,
              current_task: 0,
            })
          else
            workers,
        restricted_req' = restricted_req.union(Set(k)),
        closed_issues' = closed_issues,
        paused' = paused,
        dry_run' = dry_run,
        host_ok' = host_ok,
        next_epoch' = next_epoch,
        now' = now,
        accepted_ops' = accepted_ops,
        dispatch_snaps' = dispatch_snaps,
        stale_poll_dropped' = stale_poll_dropped,
      }
    }
  }

  action recoverWorker(wId: WorkerId): bool = all {
    WORKERS.contains(wId),
    workers.get(wId).status == WorkerFaulted,
    workers' = workers.put(wId, { ...workers.get(wId), status: WorkerIdle }),
    tasks' = tasks,
    closed_issues' = closed_issues,
    paused' = paused,
    dry_run' = dry_run,
    host_ok' = host_ok,
    next_epoch' = next_epoch,
    now' = now,
    accepted_ops' = accepted_ops,
    restricted_req' = restricted_req,
    dispatch_snaps' = dispatch_snaps,
    stale_poll_dropped' = stale_poll_dropped,
  }

  action tick: bool = all {
    now < MAX_TIME,
    now' = now + 1,
    tasks' = tasks,
    workers' = workers,
    closed_issues' = closed_issues,
    paused' = paused,
    dry_run' = dry_run,
    host_ok' = host_ok,
    next_epoch' = next_epoch,
    accepted_ops' = accepted_ops,
    restricted_req' = restricted_req,
    dispatch_snaps' = dispatch_snaps,
    stale_poll_dropped' = stale_poll_dropped,
  }

  action step: bool = any {
    {
      nondet k = TASK_KEYS.oneOf()
      nondet i = ISSUES.oneOf()
      nondet wt = Set(WtNoPrClean, WtNoPrUnpushedDiff).oneOf()
      nondet safe4 = Set(true, false).oneOf()
      enqueue(k, i, wt, safe4)
    },
    {
      nondet i = ISSUES.oneOf()
      closeIssue(i)
    },
    {
      nondet w = WORKERS.oneOf()
      nondet k = TASK_KEYS.oneOf()
      assignTask(w, k)
    },
    {
      nondet w = WORKERS.oneOf()
      nondet k = TASK_KEYS.oneOf()
      nondet pr = PRS.oneOf()
      attachPr(w, k, pr)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      enterMergeQueue(k)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      dropFromMergeQueue(k)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      stalePollDrop(k)
    },
    {
      nondet w = WORKERS.oneOf()
      fastFail(w)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      cooldownExpire(k)
    },
    {
      nondet w = WORKERS.oneOf()
      nondet k = TASK_KEYS.oneOf()
      steal(w, k)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      mergePr(k)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      warnIssueCloseLeak(k)
    },
    {
      nondet k = TASK_KEYS.oneOf()
      requestRestricted(k)
    },
    {
      nondet w = WORKERS.oneOf()
      recoverWorker(w)
    },
    tick,
  }

  // ---------------------------------------------------------------------------
  // 12 Non-Vacuous Invariants + Composite `inv`
  // ---------------------------------------------------------------------------
  val noDoubleAssignmentInv: bool = and {
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      if (t.state == Assigned)
        t.lease_worker > 0 and
        workers.get(t.lease_worker).status == WorkerBusy and
        workers.get(t.lease_worker).current_task == k
      else
        t.lease_worker == 0 and t.lease_epoch == 0
    }),
    WORKERS.forall(wId => {
      val w = workers.get(wId)
      if (w.status == WorkerBusy)
        tasks.keys().contains(w.current_task) and
        tasks.get(w.current_task).state == Assigned and
        tasks.get(w.current_task).lease_worker == wId
      else
        w.current_task == 0
    }),
  }

  val repoWorkerCapInv: bool =
    busyCount(workers) <= MAX_WORKERS

  val staleEpochRejectedInv: bool = and {
    accepted_ops.forall(op => op.lease_ep > 0 and op.sub_ep == op.lease_ep),
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      t.last_epoch <= next_epoch and
      ((t.lease_epoch > 0) implies (t.lease_epoch == t.last_epoch and t.lease_epoch <= next_epoch))
    }),
    tasks.keys().forall(k1 =>
      tasks.keys().forall(k2 =>
        (k1 != k2 and tasks.get(k1).lease_epoch > 0 and tasks.get(k2).lease_epoch > 0)
          implies (tasks.get(k1).lease_epoch != tasks.get(k2).lease_epoch)
      )
    ),
  }

  val blockedNeverAssignedInv: bool =
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      ((t.state == Blocked) implies (t.lease_worker == 0)) and
      ((t.state == Assigned) implies not(isBlockedIssue(t.issue, closed_issues)))
    })

  val poisonPillEscalatedInv: bool =
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      ((t.attempts >= MAX_ATTEMPTS) implies (t.state == Escalated or t.state == Completed)) and
      ((t.state == Assigned) implies (t.attempts < MAX_ATTEMPTS))
    })

  val issueDisjointnessInv: bool =
    tasks.keys().forall(k1 =>
      tasks.keys().forall(k2 =>
        (k1 != k2 and tasks.get(k1).state != Completed and tasks.get(k2).state != Completed)
          implies (tasks.get(k1).issue != tasks.get(k2).issue)
      )
    )

  val prUniquenessInv: bool =
    tasks.keys().forall(k1 =>
      tasks.keys().forall(k2 =>
        (k1 != k2 and tasks.get(k1).state != Completed and tasks.get(k2).state != Completed and tasks.get(k1).pr > 0 and tasks.get(k2).pr > 0)
          implies (tasks.get(k1).pr != tasks.get(k2).pr)
      )
    )

  val noRestrictedAutoActionInv: bool =
    restricted_req.forall(k =>
      tasks.keys().contains(k) and
      tasks.get(k).state == Escalated and
      tasks.get(k).esc_reason == EscRestrictedAction and
      tasks.get(k).lease_worker == 0
    )

  val noUnpushedDiffLossInv: bool =
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      (t.wt_state == WtNoPrUnpushedDiff and t.wt_action != WtNone)
        implies (t.wt_action == WtHandoverExisting and t.wt_safe4)
    })

  val taskKeyUniqueInv: bool =
    tasks.keys().forall(k => tasks.get(k).key == k)

  val mergeQueueAndTerminalReleaseInv: bool =
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      Set(InMergeQueue, AwaitingIssueClose, Completed, Escalated).contains(t.state)
        implies (t.lease_worker == 0 and t.lease_epoch == 0)
    })

  val safetyRailInv: bool =
    dispatch_snaps.forall(s => not(s.was_paused) and not(s.was_dry_run) and s.host_ok)

  val inv: bool = and {
    noDoubleAssignmentInv,
    repoWorkerCapInv,
    staleEpochRejectedInv,
    blockedNeverAssignedInv,
    poisonPillEscalatedInv,
    issueDisjointnessInv,
    prUniquenessInv,
    noRestrictedAutoActionInv,
    noUnpushedDiffLossInv,
    taskKeyUniqueInv,
    mergeQueueAndTerminalReleaseInv,
    safetyRailInv,
  }

  // Witnesses (all 5 reachable in bounded random simulation)
  val stealWitness: bool =
    tasks.keys().exists(k => tasks.get(k).wt_action != WtNone)

  val poisonPillEscalatedWitness: bool =
    tasks.keys().exists(k => tasks.get(k).state == Escalated and tasks.get(k).esc_reason == EscPoisonPill)

  val mqDroppedWitness: bool =
    tasks.keys().exists(k => tasks.get(k).state == Queued and tasks.get(k).pr > 0 and tasks.get(k).attempts > 0)

  val issueCloseWarnedWitness: bool =
    tasks.keys().exists(k => tasks.get(k).issue_close_warned)

  val stalePollDroppedWitness: bool =
    stale_poll_dropped

  // Temporal liveness properties
  temporal noExecutableTaskLostTemporal: bool =
    always(
      TASK_KEYS.forall(k =>
        (tasks.keys().contains(k) and isExecutable(tasks.get(k), closed_issues))
          .implies(
            eventually(
              tasks.keys().contains(k) and (
                tasks.get(k).state == Assigned or
                tasks.get(k).state == Completed or
                tasks.get(k).state == Escalated or
                tasks.get(k).excluded
              )
            )
          )
      )
    )

  temporal awaitingIssueCloseResolvesTemporal: bool =
    always(
      TASK_KEYS.forall(k =>
        (tasks.keys().contains(k) and tasks.get(k).state == AwaitingIssueClose)
          .implies(
            eventually(
              tasks.keys().contains(k) and (
                tasks.get(k).state == Completed or
                tasks.get(k).issue_close_warned
              )
            )
          )
      )
    )

  // Smoke test ensuring `inv` holds at `init` (also satisfies `quint test` on quint >= 0.35.0)
  run initInvTest = init.expect(inv)
}
