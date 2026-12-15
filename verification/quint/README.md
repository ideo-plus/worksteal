# `worksteal` Clean-Room Quint Formal Specification (`verification/quint/`)

> Language: **English** | [日本語](README.ja.md)

This directory contains the clean-room Quint formal specification, bounded verification module, acceptance tests, and mutant specifications built strictly from [docs/spec/srs.md](../../docs/spec/srs.md) (`REQ-WS-001`–`REQ-WS-038`) and [features/](../../features/) (`SC-001`–`SC-048`) **only**.

- **Specification isolation (clean-room principle):** States, transitions, invariants, and temporal properties were derived solely from the SRS and Gherkin scenarios without consulting the Rust implementation or implementation design documents.
- **Veil reserved-keyword avoidance:** For compatibility with Veil translation, none of the `.qnt` files use the identifier `invariant`; they use `inv` and `*Inv` instead.

## 1. File Structure

| File | Role |
| --- | --- |
| [worksteal.qnt](worksteal.qnt) | Main formal specification (types, finite constants, pure predicates, state variables, all 34 domain actions [36 including `init`/`step`], 17 non-vacuous invariants plus composite `inv`, 10 witnesses, and 2 temporal properties) |
| [worksteal_bounded.qnt](worksteal_bounded.qnt) | Bounded finite-state verification module for TLC / Veil / deeper Apalache runs (`MAX_EPOCH=3`, `MAX_TIME=3`, `max_attempts=2`, 2 tasks, 2 workers, 12 invariants, 5 witnesses, 2 temporal properties) |
| [worksteal_tests.qnt](worksteal_tests.qnt) | 55 deterministic `run *Test` tests derived from Gherkin scenarios (`SC-001`–`SC-048`, except `SC-047`) (including 14 guard-rejection `.fail()` tests) and reachability verification for all 34 domain actions |
| [worksteal_observe_traces.qnt](worksteal_observe_traces.qnt) | Scenario-restricted steps (real `worksteal` actions only) that `quint run --mbt --out-itf` uses to emit the observe-mode ITF traces in [traces_observe/](traces_observe/) (Section 5) |
| [mutants/](mutants/) | 16 mutant specifications that each intentionally violate one of 16 invariants (zero reliance on self-reported violation counters) |
| [../lean-veil/README.md](../lean-veil/README.md) | Isolated specification-side Lean 4 (Veil) environment, Veil reporting convention, and measured results |

---

## 2. Measured Evidence for the Four Anti-Vacuity Conditions

### Condition 1: Invariant Violation (`[violation]`) Detection on All 16 / 16 Mutant Specifications

Using the exact same logic as `quint-check` in `.github/workflows/ci.yml` (`quint run --max-samples=200 --invariant=targetInv <mutant>`, `quint 0.35.0`), 100% of the 16 mutant specifications triggered `[violation]`. They cover 16 of the 17 invariants; `observeImpliesPlanOnlyInv` has no mutant because its only writers (`setDryRun`, `setObserveMode`) are guarded together. No self-reported violation counters are used; every violation is detected through actual state or ghost observation state recorded by main actions (`accepted_epoch_ops`, `restricted_requested`, `dispatch_snapshots`, `handover_snapshots`, and the plan-only entry snapshot `plan_entry_*` / `plans`).

| Mutant Specification | Targeted Invariant | Intentionally Injected Defect | Measured Result |
| --- | --- | --- | --- |
| [mutant_double_assignment.qnt](mutants/mutant_double_assignment.qnt) | `noDoubleAssignmentInv` | Allows double assignment of an already `Assigned` task | `[violation]` (64ms) |
| [mutant_repo_worker_cap.qnt](mutants/mutant_repo_worker_cap.qnt) | `repoWorkerCapInv` | Allows `reload` shrinking `max_workers` below the `Busy` count | `[violation]` (78ms) |
| [mutant_stale_epoch.qnt](mutants/mutant_stale_epoch.qnt) | `staleEpochRejectedInv` | Accepts a completion report carrying a stale `epoch` (detected via ghost `accepted_epoch_ops`) | `[violation]` (60ms) |
| [mutant_blocked_assigned.qnt](mutants/mutant_blocked_assigned.qnt) | `blockedNeverAssignedInv` | Assigns a `Blocked` task with unresolved external dependencies | `[violation]` (62ms) |
| [mutant_poison_pill.qnt](mutants/mutant_poison_pill.qnt) | `poisonPillEscalatedInv` | Returns a task to `Queued` even after reaching `attempts >= max_attempts` | `[violation]` (61ms) |
| [mutant_issue_disjointness.qnt](mutants/mutant_issue_disjointness.qnt) | `issueDisjointnessInv` | Allows overlapping `linked_issues` across active tasks | `[violation]` (59ms) |
| [mutant_pr_uniqueness.qnt](mutants/mutant_pr_uniqueness.qnt) | `prUniquenessInv` | Allows linking the same `pr_number` to multiple active tasks | `[violation]` (66ms) |
| [mutant_restricted_action.qnt](mutants/mutant_restricted_action.qnt) | `noRestrictedAutoActionInv` | Keeps a task `Assigned` instead of transitioning to `Escalated` after a restricted-action request (detected via ghost `restricted_requested`) | `[violation]` (56ms) |
| [mutant_unpushed_diff_loss.qnt](mutants/mutant_unpushed_diff_loss.qnt) | `noUnpushedDiffLossInv` | Executes `WtNewFromBase` when unpushed local diffs remain and safety conditions are not met (detected via task state plus ghost `handover_snapshots`) | `[violation]` (59ms) |
| [mutant_task_key_unique.qnt](mutants/mutant_task_key_unique.qnt) | `taskKeyUniqueInv` | Overwrites an existing task entry's surrogate key with an inconsistent key | `[violation]` (54ms) |
| [mutant_merge_queue_release.qnt](mutants/mutant_merge_queue_release.qnt) | `mergeQueueAndTerminalReleaseInv` | Leaves the worker lease unreleased upon transitioning to `InMergeQueue` | `[violation]` (75ms) |
| [mutant_safety_rail.qnt](mutants/mutant_safety_rail.qnt) | `safetyRailInv` | Assigns a task while `global_paused == true` (detected via ghost `dispatch_snapshots`) | `[violation]` (61ms) |
| [mutant_plan_only_assign.qnt](mutants/mutant_plan_only_assign.qnt) | `planOnlyNoEpochIssuedInv` | Assigns a task (issues an epoch) in observe mode | `[violation]` (53ms) |
| [mutant_plan_only_steal.qnt](mutants/mutant_plan_only_steal.qnt) | `planOnlyNoNewLeaseInv` | Hands a stolen task to a new worker under a new lease in observe mode, without touching the epoch counter | `[violation]` (56ms) |
| [mutant_plan_only_steal_escalate.qnt](mutants/mutant_plan_only_steal_escalate.qnt) | `planOnlyNoStealEscalationInv` | Applies the `EscUnpushedDiffUnsafe` escalation branch of a steal in observe mode | `[violation]` (55ms) |
| [mutant_plan_head_twice.qnt](mutants/mutant_plan_head_twice.qnt) | `planHeadPerRepoInv` | Emits a second plan for the same repository in the same scheduling round | `[violation]` (52ms) |

### Condition 2: Reachability of All 34 Domain Actions, Gherkin Scenario Replay, and Witness Reachability

- `quint test` (`quint 0.35.0`):
  - `worksteal.qnt`: 1 / 1 passed (40ms)
  - `worksteal_bounded.qnt`: 1 / 1 passed (19ms)
  - `worksteal_tests.qnt`: **55 / 55 passed (6876ms)** (including 14 guard-rejection `.fail()` tests)
- All 34 domain actions (excluding `init` and `step`) are confirmed reachable and exercised in test scenarios:
  - Task enqueue, sync, blocker addition, priority, exclusion (7): `enqueueTask`, `syncGitHubCloseIssue`, `syncGitHubAddBlocker`, `setTaskExcluded`, `reprioritizeTask`, `promoteStalePr`, `pushToLocalDeque`
  - Assignment, work stealing, dry-run / observe-mode planning, PR linking, worktree state (7): `assignTask`, `dryRunEvaluate`, `dryRunEvaluateSteal` (handover and escalation plans), `beginPlanRound`, `stealTask`, `attachPr`, `updateWorktreeState`
  - Composite heartbeat, timeout, backoff (5): `heartbeatExtend`, `heartbeatObserveIdle`, `heartbeatFastFail`, `heartbeatExpireLease`, `cooldownExpire`
  - Fencing, observation, issue-close grace, restricted actions, manual resolution (6): `reportComplete`, `verifyPushGate`, `observeGitHub` (all 4 kinds plus duplicate/delayed/out-of-order and `stalePoll` drop via per-task `last_webhook_observed_at`), `checkIssueCloseGrace`, `requestRestrictedAction` (all 5 restricted domains), `manualResolveEscalated` (both complete and recover)
  - Operational safety rails, recovery, time advancement (9): `setGlobalPause`, `setRepoPause`, `setDryRun`, `setObserveMode`, `reloadRepoConfig` (valid, invalid schema, and shrink-below-busy rejection), `updateHostResources`, `recoverWorker`, `daemonRestart`, `advanceTime`
- **Random exploration witness measurements (`quint run --witnesses`):**
  - `worksteal_bounded.qnt` (2000 samples x 25 steps, 146ms, 0 violations): **5 / 5 witnesses reached with non-zero counts**
    - `stealWitness`: 74 / 2000 (3.70%)
    - `poisonPillEscalatedWitness`: 25 / 2000 (1.25%)
    - `mqDroppedWitness`: 66 / 2000 (3.30%)
    - `issueCloseWarnedWitness`: 21 / 2000 (1.05%)
    - `stalePollDroppedWitness`: 127 / 2000 (6.35%)
  - `worksteal.qnt` (5000 samples x 120 steps, 3800ms, 0 violations): `stealWitness` (8/5000), `mqDroppedWitness` (16/5000), `issueCloseWarnedWitness` (25/5000), and `stalePollDroppedWitness` (618/5000) reached. Because the 11–12-step chain of 3 consecutive failures plus 2 steals (`poisonPillEscalatedWitness`) is rare under uniform random selection across 31 actions, it is covered by `worksteal_tests.qnt` (`sc019PoisonPillAndManualResolveTest`) and `worksteal_bounded.qnt` (1.25% random reachability and Veil 58.26M-state exhaustive check).
  - Observe-mode witnesses on `worksteal.qnt`: see Section 5.3 for the measured counts.

### Condition 3: Mapping Between State Variables, Actions, Invariants, Requirements, Scenarios, and Implementation Responsibilities

#### 3.1 State Variables and Implementation Responsibilities

| Quint State Variable | Meaning in the Abstract Model | Implementation Responsibility (Functional Core / Shell) |
| --- | --- | --- |
| `tasks: TaskKey -> Task` | Task ledger uniquely keyed by ULID surrogate key (`linked_issues`, `parent_issue`, `pr_number`, priority, lease, `last_worker`, attempts, `last_webhook_observed_at`, worktree state) | Domain aggregate (task ledger, dependency/exclusivity checks) and SQLite WAL persistence tables |
| `workers: WorkerId -> Worker` | Per-repository isolated worker state (`Idle`/`Busy`/`Faulted`, `local_deque` [no cross-worker duplicates; purged on assign/steal], `interrupted_epochs`) | Per-repository worker-pool management and Orca worker control adapter |
| `repo_configs: RepoId -> RepoConfig` | Per-repository settings (`max_workers`, `paused`, `unpushed_diff_policy`, heartbeat/grace/retry limits) | Validated `worksteal.yaml` configuration and atomic `reload` management |
| `global_paused`, `dry_run` | Global daemon pause flag and plan-only (zero-side-effect) evaluation mode shared by `--dry-run` and observe mode | CLI / daemon operational safety-rail flags |
| `observe_mode` | Observe mode (`REQ-WS-038`): `dry_run` plus reading external state; never holds without `dry_run` | Observe-mode CLI / daemon flag |
| `host_res: HostResources` | `kern.num_files` (permille), concurrent Lean builds, concurrent Apalache runs | macOS `sysctl` / `heavy-queue status` host resource monitoring boundary |
| `github: GitHubState` | GitHub primary truth (`closed_issues`, `bug_issues`, `issue_blocked_by` DAG) | GitHub GraphQL polling and local Webhook normalization layer |
| `next_epoch: Epoch` | Monotonically increasing fencing generation counter | Generation token issuer atomically persisted in SQLite WAL |
| `now: Time` | Abstract second counter | Deterministic clock injection |
| `metrics: MetricsAndSafety` | Rejection counts, notification counts, Webhook deduplication | Prometheus `/metrics` counters and responsible Orca Bot notification effects |
| `ghost: GhostObs` | Specification-only ghost observation state (`accepted_epoch_ops`, `restricted_requested`, `dispatch_snapshots`, `handover_snapshots`, `stale_poll_dropped`, the plan-only entry snapshot `plan_entry_epoch` / `plan_entry_tasks` / `plan_entry_leases` / `plan_entry_unsafe_escalated`) and the structured plan output (`plan_round`, `plans`) | Specification-side invariant observation helper; `plans` corresponds to the structured plan output of `--dry-run` / observe mode |

#### 3.2 Seventeen Invariants Mapped to SRS Requirements and Gherkin Scenarios

| Invariant Name (`worksteal.qnt`) | Verified Property | SRS Requirements | Gherkin Scenarios |
| --- | --- | --- | --- |
| `noDoubleAssignmentInv` | Zero double assignments, bijection between task and worker leases, repository isolation | `REQ-WS-005`, `REQ-WS-014` | `SC-011`, `SC-028` |
| `repoWorkerCapInv` | Per-repository `Busy <= max_workers` (including rejecting shrink `reload` below `Busy`) | `REQ-WS-006`, `REQ-WS-032` | `SC-002`, `SC-028`, `SC-036` |
| `staleEpochRejectedInv` | Every accepted operation has `submitted_epoch == lease_epoch`; active lease epochs are pairwise unique | `REQ-WS-018`, `REQ-WS-019`, `REQ-WS-033` | `SC-012`, `SC-013`, `SC-035` |
| `blockedNeverAssignedInv` | Tasks with unresolved external `blocked_by_issues` are never assigned | `REQ-WS-008`, `REQ-WS-035` | `SC-003`, `SC-038` |
| `poisonPillEscalatedInv` | Reaching consecutive failure/steal limit always transitions to `Escalated`; no reassignment past limit | `REQ-WS-024`, `REQ-WS-026` | `SC-019` |
| `issueDisjointnessInv` | Disjoint `linked_issues` across active (non-completed) tasks | `REQ-WS-034` | `SC-037`, `SC-040` |
| `prUniquenessInv` | Unique `Some(pr_number)` across active (non-completed) tasks | `REQ-WS-034` | `SC-037`, `SC-041` |
| `noRestrictedAutoActionInv` | Task with restricted-action request stays `Escalated` + `EscRestrictedAction` + no lease until manually resolved | `REQ-WS-004`, `REQ-WS-025` | `SC-020`, `SC-021` |
| `noUnpushedDiffLossInv` | Zero new worktree creation or silent diff discard while unpushed local diffs remain (including `handover_snapshots`) | `REQ-WS-023` | `SC-017`, `SC-018` |
| `taskKeyUniqueInv` | Uniqueness of surrogate key `TaskKey` and rejection of duplicate enqueue | `REQ-WS-034` | `SC-037` |
| `mergeQueueAndTerminalReleaseInv` | No lease held in `InMergeQueue`, `AwaitingIssueClose`, `Completed`, or `Escalated` | `REQ-WS-012`, `REQ-WS-037` | `SC-005`, `SC-042`, `SC-043` |
| `safetyRailInv` | `!dry_run && !global_paused && !repo_paused && host_ok` holds on every assignment and steal | `REQ-WS-002`, `REQ-WS-003`, `REQ-WS-007` | `SC-026`, `SC-027`, `SC-029` |
| `planOnlyNoEpochIssuedInv` | While `dry_run` (including observe mode), `next_epoch` equals its value at mode entry | `REQ-WS-002`, `REQ-WS-038` | `SC-026`, `SC-048` |
| `planOnlyNoNewLeaseInv` | While `dry_run`, every active lease and every `Assigned` task was already leased at mode entry (no new `Assigned`, no new lease) | `REQ-WS-002`, `REQ-WS-038` | `SC-026`, `SC-048` |
| `planOnlyNoStealEscalationInv` | While `dry_run`, no task becomes `Escalated` with `EscUnpushedDiffUnsafe` (the escalation attached to a steal decision is planned, not applied) | `REQ-WS-023`, `REQ-WS-038` | `SC-018`, `SC-048` |
| `planHeadPerRepoInv` | Plans exist only while `dry_run`; at most one plan per repository per round, for a same-repository worker and task of the current round | `REQ-WS-002` | `SC-026`, `SC-048` |
| `observeImpliesPlanOnlyInv` | `observe_mode` implies `dry_run` | `REQ-WS-038` | `SC-048` |

#### 3.3 Verification Boundaries by Requirement and Scenario

- **Directly replayed and verified in Quint:** `SC-001`–`SC-021`, `SC-025`–`SC-032`, `SC-035`–`SC-043`, `SC-048` (`REQ-WS-001`–`026`, `REQ-WS-028`, `REQ-WS-032`–`038`). However, for `SC-018`, only the domain transition is verified in Quint (see below).
- **In-scope vs. out-of-scope for `SC-018` in Quint and MBT:**
  - In scope: `sc018WorktreeUnpushedUnsafeEscalateTest` and its MBT trace (`traces/main/sc018WorktreeUnpushedUnsafeEscalateTest.steps.json`) verify the transition to `Escalated`, reason `EscUnpushedDiffUnsafe`, a single notification to the responsible Orca Bot, and diff preservation.
  - Out of scope: embedding the original worktree path in the notice body, pinning `escalation.target_bot` and channel at creation time, holding delivery without consuming attempts on destination/channel change, deletion, invalid names, `Rejected`, or `Malformed`, holding on transient errors that hit the retry limit, and non-exposure in logs, metrics, and diagnostics. These are Outbox delivery (Imperative Shell) behaviors; because the model state does not include Outbox storage, config reload, or delivery outcomes, they are not checked in Quint or MBT.
  - Alternative verification: `sc_018_*` in `crates/worksteal-runtime/tests/shell/sc018_notice_scenarios.rs` (hold, restart, config change and recovery, `Rejected` hold, `sc_018_a_malformed_send_holds_without_spending_attempts`, `sc_018_unavailable_respects_backoff_and_holds_at_the_limit`, `sc_018_alternating_failures_beyond_the_limit_never_abandon_the_path_notice`, `sc_018_notices_without_a_path_keep_the_existing_limits`, progress of other deliveries, storage failure, logs, `sc_018_a_type_mismatched_row_never_echoes_the_path_in_diagnostics`), `sc_018_*` in `tests/orca_adapter.rs` (body, arguments, channel, destination naming rules, `ok:false`), and unit tests in `src/outbox/stored_payload.rs` (storage format).
- **Outside the Quint model:** verified at the Imperative Shell / PBT / AST linter boundary
  - `SC-022`, `SC-023`, `SC-024` (`REQ-WS-031`): startup YAML syntax, unknown keys, types, and `forbidden_models` glob matching boundary checks (PBT scope).
  - `SC-033` (`REQ-WS-027`, `REQ-WS-029`): Lean 4 7 theorems on the Rust Functional Core, `worksteal-lint` (`syn` AST linter), and ITF 1:1 MBT replay.
  - `SC-034` (`REQ-WS-030`): HTTP `GET /metrics` exposure and token non-exposure log checks.
  - `SC-047` (`REQ-WS-002`): `--dry-run` with no state DB file starts from the empty state and creates no DB file (file-system boundary; the model's `init` is the empty state, but the DB file is not modelled).
  - `REQ-WS-038` in-memory state versus the state DB: the model has one state, so a `daemonRestart` while plan-only keeps the incorporated tasks, whereas a real restart of `--dry-run` or observe mode loses them (nothing was written to the DB) and starts again from the DB or the empty state. Rust tests check that planning daemons leave the DB contents unchanged.

---

## 3. Exploration Bounds, Finite Constants, Weak Fairness Assumptions, Measured Results, and Limitations (Condition 4)

### 3.1 Model Constants and Exploration Bounds

| Parameter | Main (`worksteal.qnt`) | Bounded (`worksteal_bounded.qnt`) |
| --- | --- | --- |
| `REPOS` / `WORKERS` | `Set(1, 2)` / `Set(1, 2, 3)` | Single pool / `Set(1, 2)` |
| `TASK_KEYS` / `ISSUES` / `PRS` | `Set(1..4)` / `Set(1..6)` / `Set(1..4)` | `Set(1, 2)` / `Set(1, 2)` / `Set(1, 2)` |
| `max_attempts` | `3` | `2` |
| `MAX_EPOCH` / `MAX_TIME` | Unbounded | `3` / `3` (finite state closure) |
| `action step` branching design | All `nondet` localized inside each `any { ... }` branch | All `nondet` localized inside each branch |

### 3.2 Eventual Consistency (Liveness / Temporal Properties) and Weak Fairness Assumptions

Two temporal properties are defined in [worksteal.qnt](worksteal.qnt) and [worksteal_bounded.qnt](worksteal_bounded.qnt):

1. `noExecutableTaskLostTemporal`: every executable task eventually reaches `Assigned`, `Completed`, `Escalated`, or excluded.
2. `awaitingIssueCloseResolvesTemporal`: every `AwaitingIssueClose` task eventually reaches `Completed` or has an unclosed-issue warning emitted (`issue_close_warned`).

**Weak Fairness Assumptions:**
- Weak fairness is assumed for scheduler evaluation (`assignTask` / `stealTask`), periodic reconciliation (`observeGitHub` / `syncGitHubCloseIssue`), `checkIssueCloseGrace`, and time progression (`advanceTime` / `tick`).
- `paused` is assumed not to remain active indefinitely, and host resources are assumed to recover below thresholds within finite time.
- Because the TLC configuration auto-generated by `quint verify --backend=tlc --temporal=...` emits only `INIT`/`NEXT` without a `SPECIFICATION` (weak fairness constraints), TLC reports a `Stuttering` counterexample at State 8 (demonstrating empirically that the weak fairness assumptions in SRS Section 8.2 are essential).

### 3.3 Summary of Measured Results (`quint 0.35.0`)

| Verification Method | Command (Excerpt) | Measured Result | Target, Exploration Scope, and Status |
| --- | --- | --- | --- |
| Quint typecheck | `quint typecheck verification/quint/**/*.qnt` | All 20 files passed (0 errors, 0 warnings) | 1 main + 1 bounded + 1 test + 1 observe-trace module + 16 mutants |
| Quint deterministic tests | `quint test` (4 non-mutant files) | `worksteal`: 1/1 (47ms), `worksteal_bounded`: 1/1 (19ms), `worksteal_tests`: 55/55 (6876ms), `worksteal_observe_traces`: 1/1 (48ms) | Gherkin scenario replay + 14 guard-rejection `.fail()` tests + all 34 actions reached |
| Mutant checks | `quint run --max-samples=200 --invariant=targetInv <mutant>` | 16 / 16 `[violation]` detected (52–78ms) | Negative controls for 16 of the 17 invariants (0 self-reported counters) |
| Witness random exploration | `quint run --max-samples=2000 --max-steps=25 --invariant=inv --witnesses ... worksteal_bounded.qnt` | `[ok] No violation found` (146ms, 13699 traces/s), 5/5 witnesses reached (1.05–6.35%) | `worksteal_bounded.qnt` all 12 invariants + 5 key transitions |
| Main random exploration | `quint run --max-samples=5000 --max-steps=120 --invariant=inv --witnesses ... worksteal.qnt` | `[ok] No violation found` (3800ms, 1316 traces/s), 4/5 witnesses reached | `worksteal.qnt` all 12 invariants (measured before observe mode; Section 5.3 has the 17-invariant runs) |
| Apalache symbolic check (bounded) | `heavy-queue run --kind apalache -- quint verify --backend=apalache --max-steps=4 --invariant=inv verification/quint/worksteal_bounded.qnt` | `The outcome is: NoError` / `[ok] No violation found` (24681ms, Apalache 0.62.4, 21 VCs, 16 transitions) | `worksteal_bounded.qnt` all 12 invariants, 4-step bounded symbolic check |
| Apalache symbolic check (main) | `heavy-queue run --kind apalache -- quint verify --backend=apalache --max-steps=3 --invariant=inv verification/quint/worksteal.qnt` | `The outcome is: NoError` / `[ok] No violation found` (103759ms, Apalache 0.62.4, 26 VCs, 71 transitions) | `worksteal.qnt` all 12 invariants, 3-step bounded symbolic check (before `nondet` localization, 4 steps took 1965 s) |
| TLC explicit-state check (bounded, safety) | `heavy-queue run --kind apalache -- timeout 180 quint verify --backend=tlc --invariant=inv verification/quint/worksteal_bounded.qnt` | TLC2 v2.19: within 180 s limit, **47,926,485 generated states / 17,023,664 distinct states (depth 18)** explored, 0 violations (stopped at time limit) | `worksteal_bounded.qnt` explicit-state BFS |
| TLC temporal check (bounded) | `heavy-queue run --kind apalache -- quint verify --backend=tlc --temporal=noExecutableTaskLostTemporal,awaitingIssueCloseResolvesTemporal verification/quint/worksteal_bounded.qnt` | State 8 `Stuttering` counterexample (3623ms, 91,312 distinct states) | Quint-generated TLC config lacks `WF` constraints, detecting unfair stuttering (demonstrates necessity of weak fairness assumptions) |
| Veil exhaustive state check (bounded) | `heavy-queue run --kind lean -- quint verify --backend=veil --invariant=inv verification/quint/worksteal_bounded.qnt` (Lean `v4.35.0`) | **`[Veil] Explored 58260880 states.` / `[ok] No violation found` (222311ms)** | **Veil reporting convention:** **Exhaustive state checking not verified by the Lean kernel** via `--backend veil` (`#model_check compiled`) (target: `inv` of `verification/quint/worksteal_bounded.qnt`; not a Lean-kernel-verified proof and not a proof of the Rust implementation) |

### 3.4 Limitations Outside the Exploration Bounds

1. **Apalache bounded step depth:** Apalache `--max-steps=3` (main) and `--max-steps=4` (bounded) do not reach long multi-step chains requiring 5–12 steps (Merge Queue admission -> ejection -> steal [6 steps], fast-fail -> Cooldown -> steal [6 steps], poison-pill 3-attempt limit `Escalated` [11–12 steps], `AwaitingIssueClose` grace-period warning [5 steps], stale PR promotion [9+ steps]). These long chains are complemented by Veil exhaustive state checking (58,260,880 states of `worksteal_bounded.qnt`), random simulation (120 steps x 5000 samples), and 55 deterministic acceptance tests, while unbounded-step proofs are carried by Lean 4 (Veil `--proofs`/`#updr` and the 7 Aeneas theorems).
2. **Fairness constraints for temporal (liveness) properties:** Because the Quint CLI cannot directly embed `WF` (weak fairness) into the generated TLC config, complete temporal verification requires an explicit TLA+ `SPECIFICATION` with weak fairness.
3. **External boundaries and TCB:** Network I/O, actual GitHub API behavior, real Orca CLI processes, filesystem failures, and bypassing local `pre-push` hooks via `git push --no-verify` lie outside the model boundary.

---

## 4. Independent Quint Model for Imperative Shell Boundary (Delivery Recovery & Stop) and Shell-Specific ITF Replay (Issue #51)

Without modifying the existing assignment model ([worksteal.qnt](worksteal.qnt)) or the Lean 4 verification target (`worksteal-domain`), the delivery-recovery and stop boundary of the Imperative Shell was built as an independent Quint model ([shell_delivery_stop/](shell_delivery_stop/)).

- **File structure:**
  - [shell_delivery_stop/shell_delivery_stop.qnt](shell_delivery_stop/shell_delivery_stop.qnt): Shell boundary model separating external start requests (`requestStart`), external outcome resolution (`resolveExternalStart`), SQLite commit (`commitDeliveryToDb`), explicit operator confirmation (`operatorConfirmNotStarted`), and post-`stop_unknown` `worker-show` monitoring (`observeStopUnknown` / `monitorStopUnknown`) (22 actions, 7 invariants plus composite `inv`, following Veil conventions without the reserved keyword `invariant`).
  - [shell_delivery_stop/shell_delivery_stop_tests.qnt](shell_delivery_stop/shell_delivery_stop_tests.qnt): 6 boundaries (16 positive scenarios + 7 guard-rejection `.fail()` tests + `initInvTest` = 24 tests total).
  - [shell_delivery_stop/mutants/](shell_delivery_stop/mutants/): 11 negative-control mutants each violating one boundary of the 7 invariants (each pairs `quint run` violation detection with a deterministic `counterexampleTest`).
  - [shell_delivery_stop/traces/](shell_delivery_stop/traces/): Version-independent, deterministically generated positive scenario ITF traces (`scenarios/*.itf.json` + `*.steps.json`), all 11 mutant counterexample ITF traces (`mutants/*.itf.json` + `*.steps.json`), and `MANIFEST.json` recording SHA-256 digests of all files, generated from the real `quint` CLI via [../../scripts/gen_shell_itf_corpus.py](../../scripts/gen_shell_itf_corpus.py).
  - [../../crates/worksteal-runtime/tests/shell_itf/main.rs](../../crates/worksteal-runtime/tests/shell_itf/main.rs): **Shell-specific ITF replay driver** separate from `HarnessMirror`-dependent `TraceReplay` (`tests/mbt/`), reusing existing `ItfTrace`, `ItfState`, `ItfValue`, and `mbt::actionTaken` / `mbt::nondetPicks` (plus `.steps.json`) with 0 real-time `sleep`, mock Orca sync points, simulated clock, and real SQLite reopen observation.
- **Distinction between real Quint ITF traces and handwritten inputs:**
  - **Tests directly replaying real Quint ITF output** (`scenarios.rs`): 16 positive scenarios (`traces/scenarios/*.itf.json` + `*.steps.json`), 11 negative-control mutants (`traces/mutants/*.itf.json` + `*.steps.json`), and 1 real-runtime missing stop-recheck negative control (Scenario 4 real ITF + `SkipStopRecheckAfterTaskList`, which removes only the recheck under the same stop condition).
  - **Unit tests using minimal handwritten JSON for malformed-input validation** (`scenarios.rs`): only 5 tests (`unsupported_action_fails_replay`, `missing_expected_itf_field_fails_replay`, `duplicate_map_key_in_itf_fails_parsing`, `missing_observation_and_extra_generation_key_fail_comparison`, `reconcile_pending_commit_requires_explicit_marker_visible_pick`).

### 4.1 Six-Boundary and Eleven-Negative-Control Mapping (SRS, Gherkin, Quint Transitions, Shell ITF Observations, Negative Controls)

| # | Scenario Summary | Confirmed SRS / Gherkin ID | Quint Transitions & Invariants | Shell ITF Observation Points (Mock Orca / Real SQLite) | Negative Controls (Real Quint Mutant Counterexample ITF / Runtime Mutation) |
| --- | --- | --- | --- | --- | --- |
| 1 | Hold when prior launch outcome is unknown; never start or reassign while prior worker is confirmed alive or while pre-commit restart remains unreconciled | `REQ-WS-033` / `SC-035` | `seedUnknownOldLaunch` -> `holdUnknownStart` -> `reconcileOldRun` / `noNewGenBeforeReconcileOrWhileOldAliveInv` | `old_run_knowledge` from real `OrcaCliAdapter::reconcile_worker` and `SqliteStore::acknowledge_orca_run`, `requests_by_gen[2] == 0`, `actual_starts_by_gen[2] == 0`, real SQLite uncommitted | [mutant_unknown_as_not_started.qnt](shell_delivery_stop/mutants/mutant_unknown_as_not_started.qnt), [mutant_reassign_unreconciled_restart.qnt](shell_delivery_stop/mutants/mutant_reassign_unreconciled_restart.qnt) (each counterexample ITF replayed on real driver, catching `RecoveryHeld` / mismatch) |
| 2 | Allow reassignment after confirming not-started or stopped -> start once and commit in new generation; late stale result never overwrites current-generation commit | `REQ-WS-018`, `REQ-WS-019`, `REQ-WS-033` / `SC-012`, `SC-035` | `reconcileOldRun` -> `allowReassign` -> `beginTaskList(2)` -> `requestStart(2)` -> `resolveExternalStart(2)` -> `commitDeliveryToDb(2)` -> `deliverLateOldResult(1)` / `lateOldResultNeverOverwritesCurrentCommitInv` | `requests_by_gen[2] == 1`, `actual_starts_by_gen[2] == 1`, real SQLite `db_committed_gen == Some(2)`, independent verification of mock Orca `dispatch_id`, cross-restart cumulative `stale_epoch_rejections == 1` | [mutant_missing_gen_check.qnt](shell_delivery_stop/mutants/mutant_missing_gen_check.qnt) (counterexample ITF replayed on real driver, catching mismatch) |
| 3 | Preserve result and delivery-ID consistency across restarts before and after DB commit (both before and after external outcome is known): 0 redeliveries after commit, and when marker is invisible, hold without resending and continue reconciling under the same key | `REQ-WS-020`, `REQ-WS-033` / `SC-014`, `SC-035` | `restartBeforeDbCommit` / `restartAfterExternalOutcomeBeforeDbCommit` -> `reconcilePendingCommit` -> `commitDeliveryToDb` -> `restartAfterDbCommit` / `restartCommitConsistencyInv` | `redelivery_before_commit_count == 0` (independently tallied from mock Orca history), 0 delta on `outbox_entries.attempts` while held with invisible marker, `redelivery_after_commit_count == 0`, strict `dispatch_id` and `idempotency_key` match on real SQLite reopen | [mutant_commit_restart_redelivery.qnt](shell_delivery_stop/mutants/mutant_commit_restart_redelivery.qnt), [mutant_double_count_start_after_outcome_restart.qnt](shell_delivery_stop/mutants/mutant_double_count_start_after_outcome_restart.qnt) (each counterexample ITF replayed on real driver, catching mismatch) |
| 4 | Stop request during `task-list` prevents starting `worker-start` | `REQ-WS-033` / `SC-035` | `beginTaskList(1)` -> `requestStop` -> `abortBeforeWorkerStart` / `noStartAfterStopDuringTaskListInv` | Stop at mock Orca simulated-clock sync point (1 s), `unregistered_orca_requests == 0`, `requests_by_gen[1] == 0`, `actual_starts_by_gen[1] == 0`, no real SQLite commit | [mutant_missing_stop_recheck.qnt](shell_delivery_stop/mutants/mutant_missing_stop_recheck.qnt) (counterexample ITF replay) + real `SyncDriver::drive_until` missing stop-recheck (`SkipStopRecheckAfterTaskList`) |
| 5 | Stop request after `worker-start` begins or after external outcome is known (before DB commit) requires SQLite commit if outcome is known, and permits persisting only the same delivery ID only when outcome is unknown (including invisible-marker hold, re-stop before reconcile, and same-key reconciliation after restart) | `REQ-WS-033` / `SC-035` | `requestStop` (`PhaseWorkerStarting` / `PhaseStartOutcomeKnown` / `PhaseHeld`) -> (`resolveExternalStart` -> `commitDeliveryToDb` -> `finishStopAfterCommit` -> `reopenDbAfterStop`) or (`finishStopPreservingUnconfirmed` -> `restartFromStoppedUnconfirmed` -> `reconcilePendingCommit(markerVisible)`) / `startedWorkPersistedOnStopInv` | Within the same `SyncDriver::drive_until` round, FIFO + `SyncPointOrcaPort::record_start` sync point fires `stop()` and observes post-outcome pre-DB-commit stop (`calls == ["list", "start", "record"]`, `clock == 147`, `interrupted == true`, SQLite reopen verification), plus real SQLite `OrcaStartUnconfirmed` persistence, re-stop, and invisible-marker hold verification | [mutant_stop_drops_commit.qnt](shell_delivery_stop/mutants/mutant_stop_drops_commit.qnt) (drops commit), [mutant_stop_discards_unconfirmed.qnt](shell_delivery_stop/mutants/mutant_stop_discards_unconfirmed.qnt) (discards unconfirmed delivery), [mutant_stop_known_outcome_keeps_key_only.qnt](shell_delivery_stop/mutants/mutant_stop_known_outcome_keeps_key_only.qnt) (drops known outcome by keeping only the key) |
| 6 | Automatic reconciliation on absence from list holds as `KnowUnknown`, and only explicit operator confirmation (`confirm-not-started`) transitions to `KnowNotStarted`; after `stop_unknown`, never resend `worker-stop`, only monitor via `worker-show` and notify once (Issue #73 Option 1 + Option 1a) | `REQ-WS-033` / `SC-035` | `operatorConfirmNotStarted`, `observeStopUnknown`, `monitorStopUnknown` / `noAutoNotStartedWithoutOperatorConfirmInv`, `noRepeatStopAfterStopUnknownInv` | Real `SqliteStore::confirm_not_started` and `OrcaCliAdapter::reconcile_worker`, `stop_worker_calls_after_unknown == 0`, `stop_show_checks` | [mutant_auto_reconcile_not_started.qnt](shell_delivery_stop/mutants/mutant_auto_reconcile_not_started.qnt), [mutant_repeat_stop_after_stop_unknown.qnt](shell_delivery_stop/mutants/mutant_repeat_stop_after_stop_unknown.qnt) (each counterexample ITF replayed on real driver, catching mismatch) |

### 4.2 Exploration Bounds, Finite Constants, Measured Results, and Limitations

- **Finite constants and exploration bounds:** `GENS = Set(1, 2)` (2 generations), single-task unit.
  - `quint test verification/quint/shell_delivery_stop/shell_delivery_stop_tests.qnt`: all 24 tests passed (16 positive, 7 guard-rejection `.fail()`, 1 `initInvTest`).
  - `quint run --max-steps=20 --max-samples=2000 --invariant=inv verification/quint/shell_delivery_stop/shell_delivery_stop.qnt`: `[ok] No violation found` (143ms).
  - All 11 negative-control mutants (`quint run --max-steps=15 --invariant=targetInv`): 11 / 11 `[violation]` detected.
  - Apalache bounded symbolic check (`--kind apalache`, `quint verify --max-steps=12 --invariant=inv`): `The outcome is: NoError` / `[ok] No violation found` (120874ms, 12 VCs, 22 transitions).
  - Shell-specific ITF replay (`RUSTFLAGS="-D warnings" cargo test -p worksteal-runtime --test shell_itf --locked`): 36 / 36 passed (16 real Quint ITF positive scenarios + 11 mutant counterexamples + 1 runtime negative control + 1 `LaunchedUnrecorded` gate retry + 7 unit tests).
- **Limitations outside the exploration bounds:**
  1. **Bounded steps and generations:** Apalache is bounded to 12 steps and the model to 2 generations (`gen ∈ {1, 2}`) and 1 task. Multi-reassignment chains of 3+ generations and chains exceeding 12 steps are complemented by random exploration (20 steps x 2000 samples) and Rust integration tests.
  2. **Multi-task concurrency and OS process boundaries:** Concurrent multi-task launch races are complemented by `tests/shell/simultaneous_launches.rs`, real OS signals, sockets, and filesystem faults by `tests/shell/` and `crates/worksteal-cli/tests/e2e/`, and real Orca / GitHub network boundaries lie outside the model (TCB).
- **Common verification requirement (`REQ-WS-029`):** Any unsupported action, missing required expected value (including ITF variables and duplicate map keys), missing required observation (mock Orca / real SQLite / unregistered start requests / unhandled committed rows), or mismatch between expected and observed values causes replay failure. For Orca Bot operations, regenerate ITF traces with `python3 -B scripts/gen_shell_itf_corpus.py` and check drift with `--check`.

---

## 5. Observe Mode (`REQ-WS-038`) and Plan-Only Evaluation (`REQ-WS-002`)

### 5.1 Representation and Rationale

- **One plan-only rule, shared by `--dry-run` and observe mode.** `REQ-WS-038` requires observe mode to follow the same state-transition rules as `--dry-run`, differing only in reading external state. In [worksteal.qnt](worksteal.qnt) the only transitions that issue a fencing epoch are `assignTask` and `stealTask` (including the `EscUnpushedDiffUnsafe` escalation branch that belongs to a steal decision), and both are guarded by `not(dry_run)`. Observe mode therefore sets the same `dry_run` flag instead of introducing a second guard, so the two modes cannot drift apart.
- **`observe_mode` is a separate variable, but only as a mode label.** `setObserveMode(true)` sets `observe_mode` and `dry_run` together, `setObserveMode(false)` clears both, and `setDryRun` is disabled while observing. No transition rule reads `observe_mode`. It exists so that an MBT trace states which mode the implementation must run in (`SC-047` and `SC-048` differ in what is read, not in how state changes), and `observeImpliesPlanOnlyInv` rules out observe mode without the plan-only flag.
- **External reads are the existing ingestion actions.** An unowned open issue becoming a task is `enqueueTask`; PR, label, and close observations are `observeGitHub`, `syncGitHubCloseIssue`, and `syncGitHubAddBlocker`; heartbeats, expiry, and host resources are `heartbeat*`, `heartbeatExpireLease`, and `updateHostResources`. Their rules are unchanged in plan-only mode, so they are reflected in state. Whether a plain `--dry-run` receives such inputs is an I/O question outside the model; no guard was added for it.
- **Plans are structured output, recorded in ghost state.** `dryRunEvaluate` (assignment; now also requires `last_epoch == 0` and a same-repository task, as `assignTask` does), the new `dryRunEvaluateSteal` (plan kind `PlanStealHandover` or `PlanStealEscalate`, chosen by the same `decideWorktreeAction` as `stealTask`), and the new `beginPlanRound` write only `ghost.plans` and `ghost.plan_round`. Assignment and steal plans share one slot per repository per round, because both take the head of the repository's queue through the same `isSelectedByPriority`.
- **Entry snapshot.** Entering plan-only mode (`setDryRun(true)` or `setObserveMode(true)`) records `next_epoch`, the task keys, the active leases (`{key, epoch}`), and the tasks already escalated with `EscUnpushedDiffUnsafe`. The plan-only invariants compare the current state with this snapshot, so leases held at entry may be extended, expire, or be released while no new lease, `Assigned` task, epoch, or steal escalation appears.

### 5.2 ITF Traces for MBT

- **Scenario traces from `quint test`** (regenerated by [../../scripts/gen_mbt_corpus.py](../../scripts/gen_mbt_corpus.py) into `traces/main/`, `MAIN_COUNT = 55`): `sc048ObserveIngestAndPlanOnlyTest`, `sc048ObserveAssignFailTest`, `observeStealEscalatePlanOnlyTest`, `observeStealEscalateFailTest`, `observeStealHandoverPlanOnlyTest`, `planHeadPerRepoPerRoundTest`, `planHeadSecondPlanSameRepoFailTest`, and `observeIngestsHeartbeatAndExpiryTest`. The random sub-corpus (`traces/random/seed-2a/`) now also exercises the new actions.
- **Random traces from `quint run --mbt --out-itf`** in [traces_observe/](traces_observe/), regenerated by [../../scripts/gen_observe_itf.sh](../../scripts/gen_observe_itf.sh) (seed `0x2a`, 2000 samples x 20 steps). Each run stops at the first state that reaches its target, with `inv` holding there. Every action argument is a `nondet` named as in `worksteal::step`, so `mbt::nondetPicks` carries it, and `#meta.timestamp` / `#meta.description` are dropped so reruns are byte-identical.

| Trace | Step / stop condition | Action sequence (`mbt::actionTaken`) |
| --- | --- | --- |
| [sc048ObserveIngestAndPlanOnly.itf.json](traces_observe/sc048ObserveIngestAndPlanOnly.itf.json) (`SC-048`) | `sc048Step` / `sc048Stop`: empty state at observe entry, a task ingested during observe mode, a `PlanAssign` plan, `next_epoch == 0`, no `Assigned` task | `setObserveMode`, `enqueueTask` (task 3, issue 1), `dryRunEvaluate` (worker 1, task 3) |
| [observeStealEscalatePlanOnly.itf.json](traces_observe/observeStealEscalatePlanOnly.itf.json) | `observeStealStep` / `observeStealEscalateStop`: a `PlanStealEscalate` plan while the task stays `Queued` with 0 notifications | 15 steps; observe mode is entered while the task is `Assigned`, then the unsafe `updateWorktreeState`, `heartbeatFastFail`, and `cooldownExpire` are ingested before `dryRunEvaluateSteal` |
| [observeStealHandoverPlanOnly.itf.json](traces_observe/observeStealHandoverPlanOnly.itf.json) | `observeStealStep` / `observeStealHandoverStop`: a `PlanStealHandover` plan while the task stays `Queued` | 16 steps; observe mode is entered after the task is back in `Queued`, then `dryRunEvaluateSteal` |

### 5.3 Measured Results (`quint 0.35.0`)

| Check | Command (excerpt) | Result |
| --- | --- | --- |
| Deterministic tests | `quint test worksteal_tests.qnt` | 55 / 55 passed (6876ms), including the 8 observe-mode and plan tests of Section 5.2 |
| Negative controls | `quint run --max-samples=200 --invariant=targetInv mutants/mutant_plan_*.qnt` | 4 / 4 `[violation]` (52–56ms): one each for the assignment guard, the steal-handover guard, the steal-escalation guard, and the one-plan-per-repository guard |
| Random exploration, 17 invariants | `heavy-queue run -- quint run worksteal.qnt --seed=0x2b --max-samples=100000 --max-steps=80 --invariant=inv --witnesses ...` | `[ok] No violation found` (547054ms). Witnesses: `observeIngestWitness` 51866 / 100000, `observeLeaseReleasedWitness` 1837, `observePlanAssignWitness` 5820, `observePlanStealHandoverWitness` 37, `observePlanStealEscalateWitness` 1, `stealWitness` 74 |
| Random exploration, 17 invariants | same with `--seed=0x2a --max-samples=20000 --max-steps=60` (plus `poisonPillEscalatedWitness`) | `[warning] No violation found, but no trace reached observePlanStealEscalateWitness, poisonPillEscalatedWitness` (59861ms). No invariant was violated; the escalation plan is also covered by `observeStealEscalatePlanOnlyTest` and its `traces_observe/` trace |
| Apalache symbolic check (main, 17 invariants) | `heavy-queue-quint-verify -- --invariant=inv --max-steps=3 verification/quint/worksteal.qnt` (ran on a Spark host) | `The outcome is: NoError` / `[ok] No violation found` (140734ms). Three steps reach observe-mode entry, ingestion, and an assignment plan, but not a steal plan |
| Observe-mode ITF traces | `scripts/gen_observe_itf.sh` | 3 / 3 targets reached (3, 15, and 16 steps); two consecutive runs are byte-identical |
| Docs gate | `python3 -B scripts/check_docs_consistency.py` | Passes once the revised SRS and `features/04_config_and_operations.feature` (`SC-047`, `SC-048`) land, except that `SC-047` then needs a Rust `sc_047_*` test |

### 5.4 Limits and Open Points

1. **Out of model:** the absent state DB file and its non-creation (`SC-047`), `status` and `/metrics` responses, and the absence of Orca, Git, GitHub, and DB writes. These are Imperative Shell behaviors for MBT and shell tests.
2. **Notifications during observe mode:** in plan-only mode, as in `--dry-run`, expiry and fast-fail at the attempt limit and `requestRestrictedAction` still reach `Escalated` and increment `lieutenant_notifications`. `checkIssueCloseGrace` never moves to `Escalated`: when the linked issues are still open after the grace period it keeps `AwaitingIssueClose` and only records the unclosed-issue warning (`issue_close_warned` and `lieutenant_notifications`), as `REQ-WS-037` requires. The revised `REQ-WS-038` applies these state changes in memory and emits the responsible-Orca-Bot notices only as planned operations, never sending them. The model's `lieutenant_notifications` counts the decision to notify, not an actual send; not sending lies outside the model (in the Shell) and is enforced by the planning core emitting no port requests. The model is unchanged.
3. **Head order within a priority tier:** `isSelectedByPriority` allows any task of the top tier, so "the head of the queue" is modelled as "one top-tier candidate". The queue order inside a tier (for example by enqueue time) is not modelled.
4. **Scope of planning:** `REQ-WS-002` speaks of assignment plans only; this model plans assignment and steal, one combined plan per repository per round.
5. **Not re-run:** [worksteal_bounded.qnt](worksteal_bounded.qnt) is unchanged and does not model observe mode. The Apalache, TLC, and Veil rows in Section 3.3 were measured on the 12-invariant model; only the 3-step Apalache check of `worksteal.qnt` was re-run (Section 5.3).
6. **One state for memory and DB:** `REQ-WS-038` separates the in-memory state from the state DB, but the model has one state. `daemonRestart` during plan-only mode therefore keeps the tasks that observe mode ingested, while a real restart would lose them because they were never written to the DB.
7. **Replayer impact:** the Rust MBT replayer must accept the new actions (`setObserveMode`, `beginPlanRound`, `dryRunEvaluateSteal`), the `observe_mode` variable, and the new `ghost` fields before the regenerated `traces/` corpus replays.
