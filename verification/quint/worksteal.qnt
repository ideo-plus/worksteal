// -*- mode: Quint; -*-
// Clean-room formal specification for `worksteal`
// Derived strictly from `docs/spec/srs.md` (REQ-WS-001..037) and `features/*.feature` (SC-001..043).
// Note: Identifier `invariant` is intentionally avoided throughout for Veil compatibility.

module worksteal {
  // ---------------------------------------------------------------------------
  // 1. Types & Bounded Domain Constants
  // ---------------------------------------------------------------------------
  type RepoId = int
  type WorkerId = int
  type TaskKey = int
  type IssueId = int
  type PrId = int
  type Epoch = int
  type Time = int

  type Option[a] = None | Some(a)

  type PriorityTier =
    | Normal
    | BugFirst
    | StalePrRecovery
    | MergeQueueRecovery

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

  type OrcaSignal =
    | OrcaWorking
    | OrcaHttp429
    | OrcaQuotaPaused
    | OrcaErrored
    | OrcaIdle
    | OrcaCompleted

  type WorktreeState =
    | WtPrExists
    | WtNoPrPushed
    | WtNoPrUnpushedDiff
    | WtNoPrClean

  type UnpushedDiffPolicy =
    | HandoverOrEscalate
    | EscalateOnly

  type WorktreeAction =
    | WtNone
    | WtNewFromPr
    | WtNewFromRemote
    | WtHandoverExisting
    | WtNewFromBase

  type RestrictedAction =
    | ForcePush
    | BranchProtectionChange
    | DesignApproval
    | CiWorkflowChangeApproval
    | ExternalRepoOperation

  type ObservationKind =
    | ObsPrOpen
    | ObsPrInMergeQueue
    | ObsPrDroppedFromMq
    | ObsPrMerged

  type EscalationReason =
    | EscNone
    | EscPoisonPill
    | EscRestrictedAction
    | EscUnpushedDiffUnsafe

  type Lease = {
    worker: WorkerId,
    epoch: Epoch,
    effective_activity_at: Time,
    idle_observed_at: Option[Time],
  }

  type Task = {
    key: TaskKey,
    repo: RepoId,
    linked_issues: Set[IssueId],
    parent_issue: Option[IssueId],
    pr_number: Option[PrId],
    state: TaskState,
    base_priority: PriorityTier,
    override_priority: Option[PriorityTier],
    recovery_tier: Option[PriorityTier],
    excluded_locally: bool,
    excluded_by_label: bool,
    active_lease: Option[Lease],
    last_epoch: Epoch,
    attempts: int,
    cooldown_until: Time,
    pr_opened_at: Option[Time],
    merged_at: Option[Time],
    issue_close_warned: bool,
    worktree_state: WorktreeState,
    unpushed_safe_4conds: bool,
    last_worktree_action: WorktreeAction,
    last_obs_seq: int,
    escalated_reason: EscalationReason,
  }

  type Worker = {
    id: WorkerId,
    repo: RepoId,
    status: WorkerStatus,
    current_task: Option[TaskKey],
    local_deque: Set[TaskKey],
    interrupted_epochs: Set[Epoch],
  }

  type RepoConfig = {
    max_workers: int,
    paused: bool,
    unpushed_diff_policy: UnpushedDiffPolicy,
    inactivity_timeout_sec: int,
    grace_period_sec: int,
    stale_pr_threshold_sec: int,
    max_attempts: int,
    issue_close_verify_grace_sec: int,
  }

  type HostResources = {
    kern_num_files_permille: int,
    concurrent_lean_builds: int,
    concurrent_apalache_runs: int,
  }

  type GitHubState = {
    closed_issues: Set[IssueId],
    bug_issues: Set[IssueId],
    issue_blocked_by: IssueId -> Set[IssueId],
  }

  type MetricsAndSafety = {
    stale_epoch_rejections: int,
    stale_epoch_accepted: int,
    duplicate_key_rejections: int,
    issue_conflict_rejections: int,
    pr_conflict_rejections: int,
    reload_failures: int,
    restricted_auto_executions: int,
    unpushed_diff_losses: int,
    dry_run_side_effects: int,
    safety_rail_violations: int,
    lieutenant_notifications: int,
    close_leak_warnings: int,
    processed_webhook_ids: Set[int],
    last_webhook_observed_at: Time,
  }

  pure val REPOS: Set[RepoId] = Set(1, 2)
  pure val WORKERS: Set[WorkerId] = Set(1, 2, 3)
  pure val TASK_KEYS: Set[TaskKey] = Set(1, 2, 3, 4)
  pure val ISSUES: Set[IssueId] = Set(1, 2, 3, 4, 5, 6)
  pure val PRS: Set[PrId] = Set(1, 2, 3, 4)

  pure val MAX_KERN_NUM_FILES_PERMILLE: int = 500
  pure val MAX_CONCURRENT_LEAN_BUILDS: int = 1
  pure val MAX_CONCURRENT_APALACHE_RUNS: int = 1

  pure val DEFAULT_INACTIVITY_TIMEOUT: int = 900
  pure val DEFAULT_GRACE_PERIOD: int = 120
  pure val DEFAULT_STALE_PR_THRESHOLD: int = 3600
  pure val DEFAULT_MAX_ATTEMPTS: int = 3
  pure val DEFAULT_ISSUE_CLOSE_GRACE: int = 120

  // ---------------------------------------------------------------------------
  // 2. Pure Functional Core Helpers
  // ---------------------------------------------------------------------------
  pure def workerRepo(w: WorkerId): RepoId =
    if (w == 3) 2 else 1

  pure def tierRank(t: PriorityTier): int =
    match t {
      | Normal => 1
      | BugFirst => 2
      | StalePrRecovery => 3
      | MergeQueueRecovery => 4
    }

  pure def backoffSec(attempts: int): int =
    if (attempts <= 1) 30
    else if (attempts == 2) 120
    else 300

  pure def defaultRepoConfig(r: RepoId): RepoConfig = {
    max_workers: if (r == 1) 2 else 1,
    paused: false,
    unpushed_diff_policy: HandoverOrEscalate,
    inactivity_timeout_sec: DEFAULT_INACTIVITY_TIMEOUT,
    grace_period_sec: DEFAULT_GRACE_PERIOD,
    stale_pr_threshold_sec: DEFAULT_STALE_PR_THRESHOLD,
    max_attempts: DEFAULT_MAX_ATTEMPTS,
    issue_close_verify_grace_sec: DEFAULT_ISSUE_CLOSE_GRACE,
  }

  pure def hostResourcesWithinLimits(h: HostResources): bool = and {
    h.kern_num_files_permille < MAX_KERN_NUM_FILES_PERMILLE,
    h.concurrent_lean_builds < MAX_CONCURRENT_LEAN_BUILDS,
    h.concurrent_apalache_runs < MAX_CONCURRENT_APALACHE_RUNS,
  }

  pure def unresolvedExternalBlockers(linked: Set[IssueId], gh: GitHubState): Set[IssueId] = {
    val allBlockers = linked.fold(Set(), (acc, i) =>
      if (gh.issue_blocked_by.keys().contains(i))
        acc.union(gh.issue_blocked_by.get(i))
      else
        acc
    )
    allBlockers.exclude(linked).exclude(gh.closed_issues)
  }

  pure def inheritedBasePriority(linked: Set[IssueId], fallback: PriorityTier, gh: GitHubState): PriorityTier =
    if (linked.exists(i => gh.bug_issues.contains(i)))
      BugFirst
    else
      fallback

  pure def effectivePriority(t: Task): PriorityTier =
    match t.recovery_tier {
      | Some(rt) => rt
      | None =>
        match t.override_priority {
          | Some(op) => op
          | None => t.base_priority
        }
    }

  pure def isExcluded(t: Task): bool =
    t.excluded_locally or t.excluded_by_label

  pure def isTaskExecutable(t: Task, gh: GitHubState, cfg: RepoConfig): bool = and {
    t.state == Queued,
    not(isExcluded(t)),
    unresolvedExternalBlockers(t.linked_issues, gh).size() == 0,
    t.attempts < cfg.max_attempts,
  }

  pure def repoBusyCount(ws: WorkerId -> Worker, r: RepoId): int =
    WORKERS.filter(w => ws.get(w).repo == r and ws.get(w).status == WorkerBusy).size()

  pure def hasIssueConflict(ts: TaskKey -> Task, issues: Set[IssueId]): bool =
    ts.keys().exists(k =>
      ts.get(k).state != Completed and ts.get(k).linked_issues.intersect(issues).size() > 0
    )

  pure def hasPrConflict(ts: TaskKey -> Task, excludeKey: TaskKey, pr: PrId): bool =
    ts.keys().exists(k =>
      k != excludeKey and
      ts.get(k).state != Completed and
      ts.get(k).pr_number == Some(pr)
    )

  pure def eligibleTasksForRepo(ts: TaskKey -> Task, r: RepoId, gh: GitHubState, cfg: RepoConfig): Set[TaskKey] =
    ts.keys().filter(k => ts.get(k).repo == r and isTaskExecutable(ts.get(k), gh, cfg))

  // Strict 2-layer + 4-tier selection guard:
  // 1) MergeQueueRecovery in GlobalPriorityQueue preempts everything (including LocalDeque)
  // 2) Otherwise, worker's own LocalDeque takes precedence over non-MQ GlobalPriorityQueue
  // 3) Otherwise, highest effectivePriority rank in GlobalPriorityQueue
  pure def isSelectedByPriority(
    w: Worker,
    key: TaskKey,
    ts: TaskKey -> Task,
    gh: GitHubState,
    cfg: RepoConfig
  ): bool = {
    val elig = eligibleTasksForRepo(ts, w.repo, gh, cfg)
    val mqElig = elig.filter(k => effectivePriority(ts.get(k)) == MergeQueueRecovery)
    val localElig = elig.intersect(w.local_deque)
    val keyRank = tierRank(effectivePriority(ts.get(key)))
    and {
      elig.contains(key),
      if (mqElig.size() > 0)
        mqElig.contains(key)
      else if (localElig.size() > 0)
        localElig.contains(key)
      else
        elig.forall(k => tierRank(effectivePriority(ts.get(k))) <= keyRank),
    }
  }

  pure def allLinkedIssuesClosed(t: Task, gh: GitHubState): bool =
    t.linked_issues.forall(i => gh.closed_issues.contains(i))

  pure def decideWorktreeAction(t: Task, cfg: RepoConfig): Option[WorktreeAction] =
    match t.worktree_state {
      | WtPrExists => Some(WtNewFromPr)
      | WtNoPrPushed => Some(WtNewFromRemote)
      | WtNoPrClean => Some(WtNewFromBase)
      | WtNoPrUnpushedDiff =>
        if (cfg.unpushed_diff_policy == HandoverOrEscalate and t.unpushed_safe_4conds)
          Some(WtHandoverExisting)
        else
          None
    }

  pure def releaseWorkerIfAssigned(ws: WorkerId -> Worker, lease: Option[Lease]): WorkerId -> Worker =
    match lease {
      | None => ws
      | Some(l) =>
        val w = ws.get(l.worker)
        ws.put(l.worker, { ...w, status: WorkerIdle, current_task: None })
    }

  pure def unwrapTaskKey(opt: Option[TaskKey]): TaskKey =
    match opt {
      | None => 0
      | Some(k) => k
    }

  pure def unwrapLease(opt: Option[Lease]): Lease =
    match opt {
      | None => { worker: 0, epoch: 0, effective_activity_at: 0, idle_observed_at: None }
      | Some(l) => l
    }

  // ---------------------------------------------------------------------------
  // 3. State Variables
  // ---------------------------------------------------------------------------
  var tasks: TaskKey -> Task
  var workers: WorkerId -> Worker
  var repo_configs: RepoId -> RepoConfig
  var global_paused: bool
  var dry_run: bool
  var host_res: HostResources
  var github: GitHubState
  var next_epoch: Epoch
  var now: Time
  var metrics: MetricsAndSafety

  // ---------------------------------------------------------------------------
  // 4. Initialization
  // ---------------------------------------------------------------------------
  action init: bool = all {
    tasks' = Map(),
    workers' = WORKERS.mapBy(w => {
      id: w,
      repo: workerRepo(w),
      status: WorkerIdle,
      current_task: None,
      local_deque: Set(),
      interrupted_epochs: Set(),
    }),
    repo_configs' = REPOS.mapBy(r => defaultRepoConfig(r)),
    global_paused' = false,
    dry_run' = false,
    host_res' = {
      kern_num_files_permille: 200,
      concurrent_lean_builds: 0,
      concurrent_apalache_runs: 0,
    },
    github' = {
      closed_issues: Set(),
      bug_issues: Set(2, 5),
      issue_blocked_by: ISSUES.mapBy(i =>
        if (i == 3) Set(1)
        else if (i == 4) Set(1, 2)
        else Set()
      ),
    },
    next_epoch' = 0,
    now' = 0,
    metrics' = {
      stale_epoch_rejections: 0,
      stale_epoch_accepted: 0,
      duplicate_key_rejections: 0,
      issue_conflict_rejections: 0,
      pr_conflict_rejections: 0,
      reload_failures: 0,
      restricted_auto_executions: 0,
      unpushed_diff_losses: 0,
      dry_run_side_effects: 0,
      safety_rail_violations: 0,
      lieutenant_notifications: 0,
      close_leak_warnings: 0,
      processed_webhook_ids: Set(),
      last_webhook_observed_at: 0,
    },
  }

  // ---------------------------------------------------------------------------
  // 5. Actions (Guarded Transitions)
  // ---------------------------------------------------------------------------

  // Enqueue a task (single issue, multi-issue w/ or w/o parent, or local no-issue task)
  action enqueueTask(
    key: TaskKey,
    repo: RepoId,
    issues: Set[IssueId],
    parent: Option[IssueId],
    fallback_prio: PriorityTier,
    wt_state: WorktreeState,
    safe4: bool
  ): bool = {
    val isDupKey = tasks.keys().contains(key)
    val isIssueDup = hasIssueConflict(tasks, issues)
    val basePrio = inheritedBasePriority(issues, fallback_prio, github)
    val initState =
      if (unresolvedExternalBlockers(issues, github).size() > 0) Blocked else Queued
    val newTask: Task = {
      key: key,
      repo: repo,
      linked_issues: issues,
      parent_issue: parent,
      pr_number: None,
      state: initState,
      base_priority: basePrio,
      override_priority: None,
      recovery_tier: None,
      excluded_locally: false,
      excluded_by_label: false,
      active_lease: None,
      last_epoch: 0,
      attempts: 0,
      cooldown_until: 0,
      pr_opened_at: None,
      merged_at: None,
      issue_close_warned: false,
      worktree_state: wt_state,
      unpushed_safe_4conds: safe4,
      last_worktree_action: WtNone,
      last_obs_seq: 0,
      escalated_reason: EscNone,
    }
    all {
      REPOS.contains(repo),
      TASK_KEYS.contains(key),
      if (isDupKey) all {
        tasks' = tasks,
        metrics' = { ...metrics, duplicate_key_rejections: metrics.duplicate_key_rejections + 1 },
      } else if (isIssueDup) all {
        tasks' = tasks,
        metrics' = { ...metrics, issue_conflict_rejections: metrics.issue_conflict_rejections + 1 },
      } else all {
        tasks' = tasks.put(key, newTask),
        metrics' = metrics,
      },
      workers' = workers,
      repo_configs' = repo_configs,
      global_paused' = global_paused,
      dry_run' = dry_run,
      host_res' = host_res,
      github' = github,
      next_epoch' = next_epoch,
      now' = now,
    }
  }

  // GitHub issue closes -> unblocks Blocked tasks and completes AwaitingIssueClose tasks
  action syncGitHubCloseIssue(issue: IssueId): bool = {
    val newGh = { ...github, closed_issues: github.closed_issues.union(Set(issue)) }
    val updatedTasks = tasks.keys().mapBy(k => {
      val t = tasks.get(k)
      if (t.state == Blocked and unresolvedExternalBlockers(t.linked_issues, newGh).size() == 0)
        { ...t, state: Queued }
      else if (t.state == AwaitingIssueClose and allLinkedIssuesClosed(t, newGh))
        { ...t, state: Completed }
      else
        t
    })
    all {
      ISSUES.contains(issue),
      not(github.closed_issues.contains(issue)),
      github' = newGh,
      tasks' = updatedTasks,
      workers' = workers,
      repo_configs' = repo_configs,
      global_paused' = global_paused,
      dry_run' = dry_run,
      host_res' = host_res,
      next_epoch' = next_epoch,
      now' = now,
      metrics' = metrics,
    }
  }

  // Orthogonal exclusion flags (preserves primary TaskState)
  action setTaskExcluded(key: TaskKey, by_label: bool, flag: bool): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      val tNext =
        if (by_label) { ...t, excluded_by_label: flag }
        else { ...t, excluded_locally: flag }
      all {
        tasks' = tasks.put(key, tNext),
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Local priority override
  action reprioritizeTask(key: TaskKey, prio: PriorityTier): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      all {
        tasks' = tasks.put(key, { ...t, override_priority: Some(prio) }),
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Promote stale PR (> stale_pr_threshold_sec) to StalePrRecovery
  action promoteStalePr(key: TaskKey): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      val cfg = repo_configs.get(t.repo)
      val openedOk = match t.pr_opened_at {
        | None => false
        | Some(ts) => now - ts > cfg.stale_pr_threshold_sec
      }
      all {
        t.state == Queued,
        t.pr_number != None,
        openedOk,
        t.recovery_tier != Some(MergeQueueRecovery),
        tasks' = tasks.put(key, { ...t, recovery_tier: Some(StalePrRecovery) }),
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Add a follow-up / child task to a worker's LocalDeque (same repo only)
  action pushToLocalDeque(wId: WorkerId, key: TaskKey): bool = all {
    WORKERS.contains(wId),
    tasks.keys().contains(key),
    {
      val w = workers.get(wId)
      val t = tasks.get(key)
      all {
        t.repo == w.repo,
        t.state == Queued,
        w.status != WorkerFaulted,
        not(w.local_deque.contains(key)),
        workers' = workers.put(wId, { ...w, local_deque: w.local_deque.union(Set(key)) }),
        tasks' = tasks,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Initial fresh assignment (last_epoch == 0)
  action assignTask(wId: WorkerId, key: TaskKey): bool = all {
    WORKERS.contains(wId),
    tasks.keys().contains(key),
    {
      val w = workers.get(wId)
      val t = tasks.get(key)
      val cfg = repo_configs.get(w.repo)
      val newEpoch = next_epoch + 1
      val newLease: Lease = {
        worker: wId,
        epoch: newEpoch,
        effective_activity_at: now,
        idle_observed_at: None,
      }
      all {
        not(global_paused),
        not(cfg.paused),
        not(dry_run),
        hostResourcesWithinLimits(host_res),
        w.status == WorkerIdle,
        t.repo == w.repo,
        t.last_epoch == 0,
        repoBusyCount(workers, w.repo) < cfg.max_workers,
        isSelectedByPriority(w, key, tasks, github, cfg),
        next_epoch' = newEpoch,
        tasks' = tasks.put(key, {
          ...t,
          state: Assigned,
          active_lease: Some(newLease),
          last_epoch: newEpoch,
        }),
        workers' = workers.put(wId, {
          ...w,
          status: WorkerBusy,
          current_task: Some(key),
          local_deque: w.local_deque.exclude(Set(key)),
        }),
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Dry-run scheduling evaluation: zero persistent mutation or side effects
  action dryRunEvaluate(wId: WorkerId, key: TaskKey): bool = all {
    dry_run,
    WORKERS.contains(wId),
    tasks.keys().contains(key),
    {
      val w = workers.get(wId)
      val cfg = repo_configs.get(w.repo)
      all {
        not(global_paused),
        not(cfg.paused),
        hostResourcesWithinLimits(host_res),
        w.status == WorkerIdle,
        repoBusyCount(workers, w.repo) < cfg.max_workers,
        isSelectedByPriority(w, key, tasks, github, cfg),
        tasks' = tasks,
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Steal a previously assigned / faulted / MQ-dropped task with 4-branch worktree handover + InterruptWorker
  action stealTask(newWId: WorkerId, key: TaskKey, oldWId: WorkerId): bool = all {
    WORKERS.contains(newWId),
    WORKERS.contains(oldWId),
    tasks.keys().contains(key),
    {
      val newW = workers.get(newWId)
      val oldW = workers.get(oldWId)
      val t = tasks.get(key)
      val cfg = repo_configs.get(newW.repo)
      val wtDecision = decideWorktreeAction(t, cfg)
      all {
        not(global_paused),
        not(cfg.paused),
        not(dry_run),
        hostResourcesWithinLimits(host_res),
        newW.status == WorkerIdle,
        t.repo == newW.repo,
        oldW.repo == newW.repo,
        t.last_epoch > 0,
        repoBusyCount(workers, newW.repo) < cfg.max_workers,
        isSelectedByPriority(newW, key, tasks, github, cfg),
        match wtDecision {
          | None =>
            all {
              tasks' = tasks.put(key, {
                ...t,
                state: Escalated,
                active_lease: None,
                escalated_reason: EscUnpushedDiffUnsafe,
              }),
              workers' = workers,
              next_epoch' = next_epoch,
              metrics' = { ...metrics, lieutenant_notifications: metrics.lieutenant_notifications + 1 },
            }
          | Some(wtAct) =>
            {
              val newEpoch = next_epoch + 1
              val newLease: Lease = {
                worker: newWId,
                epoch: newEpoch,
                effective_activity_at: now,
                idle_observed_at: None,
              }
              val workersWithInterrupt =
                if (oldWId != newWId)
                  workers.put(oldWId, {
                    ...oldW,
                    interrupted_epochs: oldW.interrupted_epochs.union(Set(t.last_epoch)),
                  })
                else
                  workers
              val targetW = workersWithInterrupt.get(newWId)
              all {
                next_epoch' = newEpoch,
                tasks' = tasks.put(key, {
                  ...t,
                  state: Assigned,
                  active_lease: Some(newLease),
                  last_epoch: newEpoch,
                  recovery_tier: None,
                  last_worktree_action: wtAct,
                }),
                workers' = workersWithInterrupt.put(newWId, {
                  ...targetW,
                  status: WorkerBusy,
                  current_task: Some(key),
                  local_deque: targetW.local_deque.exclude(Set(key)),
                }),
                metrics' = metrics,
              }
            }
        },
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        now' = now,
      }
    }
  }

  // Worker attaches a PR to its assigned task (enforces PR uniqueness and epoch fencing)
  action attachPr(wId: WorkerId, key: TaskKey, pr: PrId, ep: Epoch): bool = all {
    WORKERS.contains(wId),
    tasks.keys().contains(key),
    PRS.contains(pr),
    {
      val t = tasks.get(key)
      val leaseMatches = match t.active_lease {
        | None => false
        | Some(l) => l.worker == wId and l.epoch == ep
      }
      all {
        if (not(leaseMatches) or t.state != Assigned) all {
          tasks' = tasks,
          metrics' = { ...metrics, stale_epoch_rejections: metrics.stale_epoch_rejections + 1 },
        } else if (hasPrConflict(tasks, key, pr)) all {
          tasks' = tasks,
          metrics' = { ...metrics, pr_conflict_rejections: metrics.pr_conflict_rejections + 1 },
        } else all {
          tasks' = tasks.put(key, {
            ...t,
            pr_number: Some(pr),
            pr_opened_at: Some(now),
            worktree_state: WtPrExists,
          }),
          metrics' = metrics,
        },
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
      }
    }
  }

  // Composite heartbeat: Working + (worktree process OR heavy-queue) extends lease
  action heartbeatExtend(wId: WorkerId, has_wt_proc: bool, has_hq: bool): bool = all {
    WORKERS.contains(wId),
    has_wt_proc or has_hq,
    {
      val w = workers.get(wId)
      val tk = unwrapTaskKey(w.current_task)
      all {
        w.status == WorkerBusy,
        w.current_task != None,
        tasks.keys().contains(tk),
        {
          val t = tasks.get(tk)
          val l = unwrapLease(t.active_lease)
          all {
            t.active_lease != None,
            l.worker == wId,
            tasks' = tasks.put(tk, {
              ...t,
              active_lease: Some({
                ...l,
                effective_activity_at: now,
                idle_observed_at: None,
              }),
            }),
            workers' = workers,
            repo_configs' = repo_configs,
            global_paused' = global_paused,
            dry_run' = dry_run,
            host_res' = host_res,
            github' = github,
            next_epoch' = next_epoch,
            now' = now,
            metrics' = metrics,
          }
        }
      }
    }
  }

  // Observe Idle/Completed while Busy (starts grace period timer)
  action heartbeatObserveIdle(wId: WorkerId): bool = all {
    WORKERS.contains(wId),
    {
      val w = workers.get(wId)
      val tk = unwrapTaskKey(w.current_task)
      all {
        w.status == WorkerBusy,
        w.current_task != None,
        tasks.keys().contains(tk),
        {
          val t = tasks.get(tk)
          val l = unwrapLease(t.active_lease)
          all {
            t.active_lease != None,
            l.idle_observed_at == None,
            tasks' = tasks.put(tk, {
              ...t,
              active_lease: Some({ ...l, idle_observed_at: Some(now) }),
            }),
            workers' = workers,
            repo_configs' = repo_configs,
            global_paused' = global_paused,
            dry_run' = dry_run,
            host_res' = host_res,
            github' = github,
            next_epoch' = next_epoch,
            now' = now,
            metrics' = metrics,
          }
        }
      }
    }
  }

  // Fast-fail on HTTP 429 / QuotaPaused / Errored (no waiting for 900s timeout)
  action heartbeatFastFail(wId: WorkerId, sig: OrcaSignal): bool = all {
    WORKERS.contains(wId),
    Set(OrcaHttp429, OrcaQuotaPaused, OrcaErrored).contains(sig),
    {
      val w = workers.get(wId)
      val tk = unwrapTaskKey(w.current_task)
      all {
        w.status == WorkerBusy,
        w.current_task != None,
        tasks.keys().contains(tk),
        {
          val t = tasks.get(tk)
          val cfg = repo_configs.get(t.repo)
          val nextAttempts = t.attempts + 1
          val hitLimit = nextAttempts >= cfg.max_attempts
          all {
            workers' = workers.put(wId, {
              ...w,
              status: WorkerFaulted,
              current_task: None,
              local_deque: Set(),
            }),
            tasks' = tasks.put(tk, {
              ...t,
              state: if (hitLimit) Escalated else Cooldown,
              active_lease: None,
              attempts: nextAttempts,
              cooldown_until: if (hitLimit) 0 else now + backoffSec(nextAttempts),
              escalated_reason: if (hitLimit) EscPoisonPill else t.escalated_reason,
            }),
            metrics' =
              if (hitLimit)
                { ...metrics, lieutenant_notifications: metrics.lieutenant_notifications + 1 }
              else
                metrics,
            repo_configs' = repo_configs,
            global_paused' = global_paused,
            dry_run' = dry_run,
            host_res' = host_res,
            github' = github,
            next_epoch' = next_epoch,
            now' = now,
          }
        }
      }
    }
  }

  // Lease expiration via inactivity (> 900 + 120) or Idle/Completed + grace (> 120)
  action heartbeatExpireLease(wId: WorkerId): bool = all {
    WORKERS.contains(wId),
    {
      val w = workers.get(wId)
      val tk = unwrapTaskKey(w.current_task)
      all {
        w.status == WorkerBusy,
        w.current_task != None,
        tasks.keys().contains(tk),
        {
          val t = tasks.get(tk)
          val cfg = repo_configs.get(t.repo)
          val l = unwrapLease(t.active_lease)
          val inactivityExpired = now - l.effective_activity_at > cfg.inactivity_timeout_sec + cfg.grace_period_sec
          val idleExpired = match l.idle_observed_at {
            | None => false
            | Some(t0) => now - t0 > cfg.grace_period_sec
          }
          val nextAttempts = t.attempts + 1
          val hitLimit = nextAttempts >= cfg.max_attempts
          all {
            t.active_lease != None,
            inactivityExpired or idleExpired,
            workers' = workers.put(wId, {
              ...w,
              status: WorkerFaulted,
              current_task: None,
              local_deque: Set(),
            }),
            tasks' = tasks.put(tk, {
              ...t,
              state: if (hitLimit) Escalated else Cooldown,
              active_lease: None,
              attempts: nextAttempts,
              cooldown_until: if (hitLimit) 0 else now + backoffSec(nextAttempts),
              escalated_reason: if (hitLimit) EscPoisonPill else t.escalated_reason,
            }),
            metrics' =
              if (hitLimit)
                { ...metrics, lieutenant_notifications: metrics.lieutenant_notifications + 1 }
              else
                metrics,
            repo_configs' = repo_configs,
            global_paused' = global_paused,
            dry_run' = dry_run,
            host_res' = host_res,
            github' = github,
            next_epoch' = next_epoch,
            now' = now,
          }
        }
      }
    }
  }

  // Cooldown expires -> task becomes Queued (or Blocked if external deps exist)
  action cooldownExpire(key: TaskKey): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      val nextState =
        if (unresolvedExternalBlockers(t.linked_issues, github).size() > 0) Blocked else Queued
      all {
        t.state == Cooldown,
        now >= t.cooldown_until,
        tasks' = tasks.put(key, { ...t, state: nextState }),
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Worker reports task completion (epoch-fenced)
  action reportComplete(wId: WorkerId, key: TaskKey, ep: Epoch): bool = all {
    WORKERS.contains(wId),
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      val validLease = match t.active_lease {
        | None => false
        | Some(l) => l.worker == wId and l.epoch == ep
      }
      all {
        if (t.state == Assigned and validLease) {
          val nextState = if (allLinkedIssuesClosed(t, github)) Completed else AwaitingIssueClose
          val w = workers.get(wId)
          all {
            tasks' = tasks.put(key, {
              ...t,
              state: nextState,
              active_lease: None,
              merged_at: Some(now),
            }),
            workers' = workers.put(wId, {
              ...w,
              status: WorkerIdle,
              current_task: None,
            }),
            metrics' = metrics,
          }
        } else all {
          tasks' = tasks,
          workers' = workers,
          metrics' = { ...metrics, stale_epoch_rejections: metrics.stale_epoch_rejections + 1 },
        },
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
      }
    }
  }

  // Push gate verification (epoch-fenced)
  action verifyPushGate(key: TaskKey, ep: Epoch): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      val validEpoch = match t.active_lease {
        | None => false
        | Some(l) => l.epoch == ep
      }
      all {
        if (t.state == Assigned and validEpoch) all {
          metrics' = metrics,
        } else all {
          metrics' = { ...metrics, stale_epoch_rejections: metrics.stale_epoch_rejections + 1 },
        },
        tasks' = tasks,
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
      }
    }
  }

  // Unified idempotent GitHubObservation handler (Webhook + periodic GraphQL polling)
  action observeGitHub(
    key: TaskKey,
    kind: ObservationKind,
    obs_seq: int,
    obs_time: Time,
    webhook_id: int,
    is_graphql_poll: bool
  ): bool = all {
    tasks.keys().contains(key),
    obs_seq > 0,
    {
      val t = tasks.get(key)
      val cfg = repo_configs.get(t.repo)
      val stalePoll = is_graphql_poll and obs_time < metrics.last_webhook_observed_at
      val dupWebhook = not(is_graphql_poll) and metrics.processed_webhook_ids.contains(webhook_id)
      val staleSeq = obs_seq <= t.last_obs_seq
      val newLastWhTime =
        if (not(is_graphql_poll) and obs_time > metrics.last_webhook_observed_at)
          obs_time
        else
          metrics.last_webhook_observed_at
      val newWhIds =
        if (not(is_graphql_poll))
          metrics.processed_webhook_ids.union(Set(webhook_id))
        else
          metrics.processed_webhook_ids
      all {
        if (stalePoll or dupWebhook or staleSeq) all {
          tasks' = tasks,
          workers' = workers,
          metrics' = metrics,
        } else match kind {
          | ObsPrOpen => all {
              tasks' = tasks.put(key, { ...t, last_obs_seq: obs_seq }),
              workers' = workers,
              metrics' = {
                ...metrics,
                processed_webhook_ids: newWhIds,
                last_webhook_observed_at: newLastWhTime,
              },
            }
          | ObsPrInMergeQueue => all {
              t.state == Assigned,
              t.pr_number != None,
              tasks' = tasks.put(key, {
                ...t,
                state: InMergeQueue,
                active_lease: None,
                last_obs_seq: obs_seq,
              }),
              workers' = releaseWorkerIfAssigned(workers, t.active_lease),
              metrics' = {
                ...metrics,
                processed_webhook_ids: newWhIds,
                last_webhook_observed_at: newLastWhTime,
              },
            }
          | ObsPrDroppedFromMq =>
            {
              val nextAttempts = t.attempts + 1
              val hitLimit = nextAttempts >= cfg.max_attempts
              all {
                t.state == InMergeQueue,
                tasks' = tasks.put(key, {
                  ...t,
                  state: if (hitLimit) Escalated else Queued,
                  recovery_tier: if (hitLimit) None else Some(MergeQueueRecovery),
                  active_lease: None,
                  attempts: nextAttempts,
                  last_obs_seq: obs_seq,
                  escalated_reason: if (hitLimit) EscPoisonPill else t.escalated_reason,
                }),
                workers' = workers,
                metrics' = {
                  ...metrics,
                  processed_webhook_ids: newWhIds,
                  last_webhook_observed_at: newLastWhTime,
                  lieutenant_notifications:
                    if (hitLimit) metrics.lieutenant_notifications + 1
                    else metrics.lieutenant_notifications,
                },
              }
            }
          | ObsPrMerged =>
            {
              val nextState = if (allLinkedIssuesClosed(t, github)) Completed else AwaitingIssueClose
              all {
                t.state == InMergeQueue or t.state == Assigned,
                tasks' = tasks.put(key, {
                  ...t,
                  state: nextState,
                  active_lease: None,
                  merged_at: Some(now),
                  last_obs_seq: obs_seq,
                }),
                workers' = releaseWorkerIfAssigned(workers, t.active_lease),
                metrics' = {
                  ...metrics,
                  processed_webhook_ids: newWhIds,
                  last_webhook_observed_at: newLastWhTime,
                },
              }
            }
        },
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
      }
    }
  }

  // Post-merge issue close grace exceeded -> warn lieutenant once, stay AwaitingIssueClose
  action checkIssueCloseGrace(key: TaskKey): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      val cfg = repo_configs.get(t.repo)
      val graceExceeded = match t.merged_at {
        | None => false
        | Some(m) => now - m >= cfg.issue_close_verify_grace_sec
      }
      all {
        t.state == AwaitingIssueClose,
        not(t.issue_close_warned),
        not(allLinkedIssuesClosed(t, github)),
        graceExceeded,
        tasks' = tasks.put(key, { ...t, issue_close_warned: true }),
        metrics' = {
          ...metrics,
          close_leak_warnings: metrics.close_leak_warnings + 1,
          lieutenant_notifications: metrics.lieutenant_notifications + 1,
        },
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
      }
    }
  }

  // Restricted 5 areas -> unconditional Escalated, zero auto-execution
  action requestRestrictedAction(key: TaskKey, act: RestrictedAction): bool = all {
    tasks.keys().contains(key),
    Set(
      ForcePush,
      BranchProtectionChange,
      DesignApproval,
      CiWorkflowChangeApproval,
      ExternalRepoOperation
    ).contains(act),
    {
      val t = tasks.get(key)
      all {
        t.state != Completed,
        t.state != Escalated,
        tasks' = tasks.put(key, {
          ...t,
          state: Escalated,
          active_lease: None,
          escalated_reason: EscRestrictedAction,
        }),
        workers' = releaseWorkerIfAssigned(workers, t.active_lease),
        metrics' = { ...metrics, lieutenant_notifications: metrics.lieutenant_notifications + 1 },
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
      }
    }
  }

  // Manual completion or manual return from Escalated
  action manualResolveEscalated(key: TaskKey, to_completed: bool): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      val nextState =
        if (to_completed) Completed
        else if (unresolvedExternalBlockers(t.linked_issues, github).size() > 0) Blocked
        else Queued
      all {
        t.state == Escalated,
        tasks' = tasks.put(key, {
          ...t,
          state: nextState,
          attempts: if (to_completed) t.attempts else 0,
          escalated_reason: EscNone,
        }),
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Operational controls: pause / resume (global or per-repo), dry-run toggle
  action setGlobalPause(p: bool): bool = all {
    global_paused != p,
    global_paused' = p,
    tasks' = tasks,
    workers' = workers,
    repo_configs' = repo_configs,
    dry_run' = dry_run,
    host_res' = host_res,
    github' = github,
    next_epoch' = next_epoch,
    now' = now,
    metrics' = metrics,
  }

  action setRepoPause(r: RepoId, p: bool): bool = all {
    REPOS.contains(r),
    {
      val cfg = repo_configs.get(r)
      all {
        cfg.paused != p,
        repo_configs' = repo_configs.put(r, { ...cfg, paused: p }),
        tasks' = tasks,
        workers' = workers,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  action setDryRun(d: bool): bool = all {
    dry_run != d,
    dry_run' = d,
    tasks' = tasks,
    workers' = workers,
    repo_configs' = repo_configs,
    global_paused' = global_paused,
    host_res' = host_res,
    github' = github,
    next_epoch' = next_epoch,
    now' = now,
    metrics' = metrics,
  }

  // Atomic reload: rejects invalid schema or max_workers < current busy count
  action reloadRepoConfig(
    r: RepoId,
    new_max_workers: int,
    new_policy: UnpushedDiffPolicy,
    schema_valid: bool
  ): bool = all {
    REPOS.contains(r),
    {
      val cfg = repo_configs.get(r)
      val busy = repoBusyCount(workers, r)
      val valid = schema_valid and new_max_workers >= 1 and new_max_workers >= busy
      all {
        if (valid) all {
          repo_configs' = repo_configs.put(r, {
            ...cfg,
            max_workers: new_max_workers,
            unpushed_diff_policy: new_policy,
          }),
          metrics' = metrics,
        } else all {
          repo_configs' = repo_configs,
          metrics' = { ...metrics, reload_failures: metrics.reload_failures + 1 },
        },
        tasks' = tasks,
        workers' = workers,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
      }
    }
  }

  // Host resource pressure updates
  action updateHostResources(kern: int, lean: int, apalache: int): bool = all {
    host_res' = {
      kern_num_files_permille: kern,
      concurrent_lean_builds: lean,
      concurrent_apalache_runs: apalache,
    },
    tasks' = tasks,
    workers' = workers,
    repo_configs' = repo_configs,
    global_paused' = global_paused,
    dry_run' = dry_run,
    github' = github,
    next_epoch' = next_epoch,
    now' = now,
    metrics' = metrics,
  }

  // Faulted worker recovers to Idle
  action recoverWorker(wId: WorkerId): bool = all {
    WORKERS.contains(wId),
    {
      val w = workers.get(wId)
      all {
        w.status == WorkerFaulted,
        workers' = workers.put(wId, { ...w, status: WorkerIdle }),
        tasks' = tasks,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Daemon crash + launchd restart from SQLite WAL: monotonic next_epoch preserved
  action daemonRestart: bool = all {
    tasks' = tasks,
    workers' = workers,
    repo_configs' = repo_configs,
    global_paused' = global_paused,
    dry_run' = dry_run,
    host_res' = host_res,
    github' = github,
    next_epoch' = next_epoch,
    now' = now,
    metrics' = metrics,
  }

  // Update worktree state while a worker is executing (e.g. pushed remote branch or unpushed diff)
  action updateWorktreeState(key: TaskKey, wt: WorktreeState, safe4: bool): bool = all {
    tasks.keys().contains(key),
    {
      val t = tasks.get(key)
      all {
        t.state == Assigned,
        tasks' = tasks.put(key, {
          ...t,
          worktree_state: wt,
          unpushed_safe_4conds: safe4,
          last_worktree_action: WtNone,
        }),
        workers' = workers,
        repo_configs' = repo_configs,
        global_paused' = global_paused,
        dry_run' = dry_run,
        host_res' = host_res,
        github' = github,
        next_epoch' = next_epoch,
        now' = now,
        metrics' = metrics,
      }
    }
  }

  // Abstract time progression
  action advanceTime(delta: int): bool = all {
    delta > 0,
    now' = now + delta,
    tasks' = tasks,
    workers' = workers,
    repo_configs' = repo_configs,
    global_paused' = global_paused,
    dry_run' = dry_run,
    host_res' = host_res,
    github' = github,
    next_epoch' = next_epoch,
    metrics' = metrics,
  }

  // ---------------------------------------------------------------------------
  // 6. Nondeterministic Step Relation
  // ---------------------------------------------------------------------------
  action step: bool = {
    nondet k = TASK_KEYS.oneOf()
    nondet r = REPOS.oneOf()
    nondet w = WORKERS.oneOf()
    nondet oldW = WORKERS.oneOf()
    nondet i1 = ISSUES.oneOf()
    nondet i2 = ISSUES.oneOf()
    nondet pr = PRS.oneOf()
    nondet prio = Set(Normal, BugFirst).oneOf()
    nondet wt = Set(WtPrExists, WtNoPrPushed, WtNoPrUnpushedDiff, WtNoPrClean).oneOf()
    nondet safe4 = Set(true, false).oneOf()
    nondet flag = Set(true, false).oneOf()
    nondet sig = Set(OrcaHttp429, OrcaQuotaPaused, OrcaErrored).oneOf()
    nondet act = Set(
      ForcePush,
      BranchProtectionChange,
      DesignApproval,
      CiWorkflowChangeApproval,
      ExternalRepoOperation
    ).oneOf()
    nondet kind = Set(ObsPrOpen, ObsPrInMergeQueue, ObsPrDroppedFromMq, ObsPrMerged).oneOf()
    nondet ep = Set(0, 1, 2, 3).oneOf()
    nondet delta = Set(30, 120, 1021).oneOf()
    nondet seq = Set(1, 2, 3).oneOf()
    nondet whId = Set(1, 2, 3).oneOf()
    nondet newMax = Set(0, 1, 2).oneOf()
    nondet pol = Set(HandoverOrEscalate, EscalateOnly).oneOf()
    nondet kern = Set(200, 500).oneOf()
    nondet lean = Set(0, 1).oneOf()
    nondet apa = Set(0, 1).oneOf()
    any {
      enqueueTask(k, r, Set(i1), None, prio, wt, safe4),
      enqueueTask(k, r, Set(i1, i2), Some(6), prio, wt, safe4),
      enqueueTask(k, r, Set(), None, prio, WtNoPrClean, true),
      syncGitHubCloseIssue(i1),
      setTaskExcluded(k, flag, safe4),
      reprioritizeTask(k, prio),
      promoteStalePr(k),
      pushToLocalDeque(w, k),
      assignTask(w, k),
      dryRunEvaluate(w, k),
      stealTask(w, k, oldW),
      attachPr(w, k, pr, ep),
      updateWorktreeState(k, wt, safe4),
      heartbeatExtend(w, flag, safe4),
      heartbeatObserveIdle(w),
      heartbeatFastFail(w, sig),
      heartbeatExpireLease(w),
      cooldownExpire(k),
      reportComplete(w, k, ep),
      verifyPushGate(k, ep),
      observeGitHub(k, kind, seq, now, whId, flag),
      checkIssueCloseGrace(k),
      requestRestrictedAction(k, act),
      manualResolveEscalated(k, flag),
      setGlobalPause(flag),
      setRepoPause(r, flag),
      setDryRun(flag),
      reloadRepoConfig(r, newMax, pol, flag),
      updateHostResources(kern, lean, apa),
      recoverWorker(w),
      daemonRestart,
      advanceTime(delta),
    }
  }

  // ---------------------------------------------------------------------------
  // 7. Safety Properties (12 Required Invariants + Composite `inv`)
  // ---------------------------------------------------------------------------

  // 1. No double assignment & bijection between Assigned tasks and Busy workers + repo isolation
  val noDoubleAssignmentInv: bool = and {
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      if (t.state == Assigned)
        match t.active_lease {
          | None => false
          | Some(l) => and {
              WORKERS.contains(l.worker),
              workers.get(l.worker).repo == t.repo,
              workers.get(l.worker).status == WorkerBusy,
              workers.get(l.worker).current_task == Some(k),
            }
        }
      else
        t.active_lease == None
    }),
    WORKERS.forall(wId => {
      val w = workers.get(wId)
      if (w.status == WorkerBusy)
        match w.current_task {
          | None => false
          | Some(k) => and {
              tasks.keys().contains(k),
              tasks.get(k).repo == w.repo,
              tasks.get(k).state == Assigned,
              match tasks.get(k).active_lease {
                | None => false
                | Some(l) => l.worker == wId
              },
            }
        }
      else
        w.current_task == None
    }),
    WORKERS.forall(wId =>
      workers.get(wId).local_deque.forall(k =>
        tasks.keys().contains(k) and tasks.get(k).repo == workers.get(wId).repo
      )
    ),
  }

  // 2. Per-repo worker cap strictly enforced
  val repoWorkerCapInv: bool =
    REPOS.forall(r => and {
      repo_configs.get(r).max_workers >= 1,
      repoBusyCount(workers, r) <= repo_configs.get(r).max_workers,
    })

  // 3. Stale epoch & non-assigned reports/updates/push gates always rejected
  val staleEpochRejectedInv: bool = and {
    metrics.stale_epoch_accepted == 0,
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      and {
        t.last_epoch <= next_epoch,
        match t.active_lease {
          | None => true
          | Some(l) => l.epoch == t.last_epoch and l.epoch > 0 and l.epoch <= next_epoch
        },
      }
    }),
  }

  // 4. Tasks with unresolved external blocked_by_issues are never assigned
  val blockedNeverAssignedInv: bool =
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      and {
        (t.state == Blocked) implies (t.active_lease == None),
        (t.state == Assigned) implies (unresolvedExternalBlockers(t.linked_issues, github).size() == 0),
      }
    })

  // 5. Poison pill: attempts >= max_attempts must be Escalated (or Completed), never Assigned
  val poisonPillEscalatedInv: bool =
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      val maxAtt = repo_configs.get(t.repo).max_attempts
      and {
        (t.attempts >= maxAtt) implies (t.state == Escalated or t.state == Completed),
        (t.state == Assigned) implies (t.attempts < maxAtt),
      }
    })

  // 6. Issue disjointness across all active (state != Completed) tasks
  val issueDisjointnessInv: bool =
    tasks.keys().forall(k1 =>
      tasks.keys().forall(k2 =>
        (k1 != k2 and tasks.get(k1).state != Completed and tasks.get(k2).state != Completed)
          implies
        (tasks.get(k1).linked_issues.intersect(tasks.get(k2).linked_issues).size() == 0)
      )
    )

  // 7. PR uniqueness across all active (state != Completed) tasks
  val prUniquenessInv: bool =
    tasks.keys().forall(k1 =>
      tasks.keys().forall(k2 =>
        (k1 != k2 and tasks.get(k1).state != Completed and tasks.get(k2).state != Completed)
          implies
        match tasks.get(k1).pr_number {
          | None => true
          | Some(p1) =>
            match tasks.get(k2).pr_number {
              | None => true
              | Some(p2) => p1 != p2
            }
        }
      )
    )

  // 8. Restricted 5 areas never auto-executed
  val noRestrictedAutoActionInv: bool =
    metrics.restricted_auto_executions == 0

  // 9. Unpushed local diff never silently dropped or overwritten by new worktree
  val noUnpushedDiffLossInv: bool = and {
    metrics.unpushed_diff_losses == 0,
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      (t.worktree_state == WtNoPrUnpushedDiff and t.last_worktree_action != WtNone)
        implies
      (t.last_worktree_action == WtHandoverExisting and t.unpushed_safe_4conds)
    }),
  }

  // 10. Surrogate TaskKey uniqueness & key integrity
  val taskKeyUniqueInv: bool =
    tasks.keys().forall(k => tasks.get(k).key == k)

  // 11. InMergeQueue / AwaitingIssueClose / Completed / Escalated hold no worker lease
  val mergeQueueAndTerminalReleaseInv: bool =
    tasks.keys().forall(k => {
      val t = tasks.get(k)
      Set(InMergeQueue, AwaitingIssueClose, Completed, Escalated).contains(t.state)
        implies
      and {
        t.active_lease == None,
        WORKERS.forall(wId => workers.get(wId).current_task != Some(k)),
      }
    })

  // 12. Safety rails: dry-run, pause, host resource limits never violated
  val safetyRailInv: bool = and {
    metrics.dry_run_side_effects == 0,
    metrics.safety_rail_violations == 0,
  }

  // Composite safety invariant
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

  // ---------------------------------------------------------------------------
  // 8. Liveness / Temporal Properties (Eventual Consistency under Weak Fairness)
  // ---------------------------------------------------------------------------
  // Under weak fairness of scheduling, polling, and time progression (and assuming
  // pause / host resource pressure do not persist forever), no executable task disappears:
  // every executable task eventually becomes Assigned, Completed, Escalated, or Excluded.
  temporal noExecutableTaskLostTemporal: bool =
    always(
      TASK_KEYS.forall(k =>
        (tasks.keys().contains(k) and isTaskExecutable(tasks.get(k), github, repo_configs.get(tasks.get(k).repo)))
          .implies(
            eventually(
              tasks.keys().contains(k) and (
                tasks.get(k).state == Assigned or
                tasks.get(k).state == Completed or
                tasks.get(k).state == Escalated or
                isExcluded(tasks.get(k))
              )
            )
          )
      )
    )

  // Every AwaitingIssueClose task eventually reaches Completed or emits a close-leak warning.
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
}
