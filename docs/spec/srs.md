# Software Requirements Specification (SRS): `worksteal`

> Language: **English** | [日本語](srs.ja.md)

- Standard: ISO/IEC/IEEE 29148-2018
- Requirements Syntax: EARS (Easy Approach to Requirements Syntax) 5 patterns
- Target Repository: `https://github.com/ideo-plus/worksteal`
- Related Issues: `https://github.com/ideo-plus/worksteal/issues/2`, `https://github.com/ideo-plus/worksteal/issues/9` (Parent Issue: `https://github.com/ideo-plus/worksteal/issues/1`)
- Target Phase: Stage 0 (Design and Requirements Freeze)

---

## 1. Purpose and Scope

### 1.1 Purpose

This document defines the functional requirements, external interface requirements, non-functional requirements, constraints, and verification plan for `worksteal`, a work-stealing task dispatcher and worker-pool coordinator operating on the Orca multi-agent development platform and GitHub Merge Queue.

This document serves as the primary authoritative requirements specification for Stage 1 onward: clean-room Quint formal specifications, Rust implementation (Functional Core / Imperative Shell), Lean 4 theorem proving, model-based testing (MBT), and property-based testing (PBT).

### 1.2 Scope

`worksteal` runs on macOS as a `launchd` resident daemon and CLI. Across multiple repositories, it monitors GitHub Issues, Open PRs, and the Merge Queue to perform deterministic task assignment to Orca workers, immediate worker release upon Merge Queue admission, responsibility-transferring work stealing for ejected PRs and remaining tasks of stopped workers, anomaly detection via composite heartbeats, split-brain prevention via fencing tokens, and poison-pill detection with escalation to the responsible Orca Bot.

Requirements decomposition, Issue creation, design approval, CI workflow change approval, and exception handling after escalation are outside the scope of `worksteal` and remain the responsibility of the responsible Orca Bot (LLM) and the owner.

### 1.3 Related Documents

- Gherkin Acceptance Scenarios:
  - [features/01_scheduling_and_merge_queue.feature](../../features/01_scheduling_and_merge_queue.feature)
  - [features/02_heartbeat_and_fencing.feature](../../features/02_heartbeat_and_fencing.feature)
  - [features/03_worktree_and_escalation.feature](../../features/03_worktree_and_escalation.feature)
  - [features/04_config_and_operations.feature](../../features/04_config_and_operations.feature)
- Domain Model and Crate Boundary Design: [docs/design/domain-and-crates.md](../design/domain-and-crates.md)
- YAML Configuration File Schema Specification: [docs/design/config-schema.md](../design/config-schema.md)

---

## 2. Glossary

| Term | Definition |
| --- | --- |
| `worksteal` | This system: a work-stealing task dispatcher consisting of a `launchd` resident daemon and a management CLI. |
| Functional Core | The pure Rust domain layer (`worksteal-domain`) with no I/O, locks, interior mutability, `unsafe`, or floating-point arithmetic. Proven in Lean 4 via Charon / Aeneas. |
| Imperative Shell | The execution layer (`worksteal-runtime`, `worksteal-cli`) responsible for side effects such as networking, CLI, SQLite WAL, and external process invocation. |
| Repository Pool (`RepoPool`) | The per-repository isolation boundary for worker pools, stealing scope, slot limits, and allowed-model constraints. |
| Task (`Task` / ULID / `TaskKey`) | A unit of work uniquely identified by a ULID surrogate key (external representation in Shell, SQLite, CLI, and logs is 26-character Crockford Base32; internal Functional Core representation is the pure 128-bit integer struct `TaskKey { hi: u64, lo: u64 }`). Holds deduplicated ascending `linked_issues` (0 or more), an optional `parent_issue`, and at most one `pr_number` (1 task = 0..1 PR). |
| Local Deque (`LocalDeque`) | A per-worker task queue holding follow-up fixes, review responses, and derived child tasks for a PR the worker created until that PR enters the Merge Queue. |
| Global Priority Queue (`GlobalPriorityQueue`) | A 4-tier priority task queue shared within a `RepoPool`. |
| Composite Heartbeat | A liveness and lease-renewal mechanism that does not depend on worker self-reporting, combining Orca status, active processes in the worktree, and last activity timestamp. |
| fast-fail | Immediately marking a worker as stopped upon detecting quota exhaustion (HTTP 429 / `paused`) or abnormal process exit without waiting for the inactivity timeout. |
| Fencing Token (`epoch`) | A monotonically increasing positive integer generation number (`FencingEpoch`) issued on every task assignment and steal, used to reject delayed writes or reports from stale workers. |
| Work Stealing (Responsibility Transfer) | Reassigning a PR ejected or errored from the Merge Queue, or remaining tasks from a faulted/lease-expired worker's local deque, to an idle worker within the same `RepoPool` for recovery. |
| Poison Pill | An anomalous state in which the same task or PR reaches the configured limit of consecutive failures or steals and does not converge under automatic retries. |
| `Escalated` | The state in which `worksteal` halts automatic intervention because a task is out of scope or exceeded retry limits, notifying the responsible Orca Bot with a cause summary. |
| Responsible Orca Bot | The Orca Bot responsible for repository decisions, exception handling, and approval requests (for example, `worksteal-bot`). |
| TCB (Trusted Computing Base) | The minimal set of axioms, toolchains, compilers, OS, and hardware that must be assumed correct to guarantee the soundness of formal verification. |

---

## 3. Stakeholders and System Boundary

### 3.1 Stakeholders

| Stakeholder | Role and Concerns |
| --- | --- |
| Owner | Decision authority for overall requirements (Q1–Q12). Requires prevention of destructive operations, host resource protection, suppression of forbidden models, and enforcement of approval boundaries. |
| Responsible Orca Bot (LLM) | Per-repository operational owner. Delegates routine flow control to `worksteal` and focuses on requirements decomposition, design approval, and `Escalated` case decisions. |
| Orca Worker | Agent executing coding, verification, and PR creation. Receives tasks without duplicate assignment or loss of working diffs. |
| Reviewer / Maintainer | Audits quality through SRS, Gherkin, Quint, Lean 4, and MBT/PBT traceability and automated verification gates. |

### 3.2 System Boundary

```mermaid
flowchart LR
    GH["GitHub (Issues, PRs, Merge Queue)"] -->|GraphQL polling| Runtime["worksteal-runtime (Imperative Shell)"]
    OrcaHook["Orca GitHub Event Forwarder"] -->|Local Webhook 127.0.0.1| Runtime
    CLI["worksteal-cli / Operator"] -->|enqueue, exclude, reprioritize, pause, resume, reload| Runtime
    YAML["worksteal.yaml"] -->|Startup / Reload Schema Check| Runtime
    Runtime -->|Pure Command| Core["worksteal-domain (Functional Core)"]
    Core -->|Pure State + DomainEffect| Runtime
    Runtime -->|Read / Write Single Writer| SQLite["SQLite WAL Store"]
    Runtime -->|Worker Control & Status| Orca["Orca CLI"]
    Runtime -->|Worktree Diff & Checkout| Git["Git Worktree"]
    Runtime -->|Host Budget Check| Host["macOS sysctl / lsof"]
    Runtime -->|Escalated Summary| Bot["Orca Bot"]
    Runtime -->|/metrics| Prom["Prometheus / vega-nas"]
```

---

## 4. Functional Requirements (EARS 5 Patterns)

Every individual requirement is written using one of the 5 EARS patterns:

- **Ubiquitous**: A requirement the system must always satisfy (`The system shall ...`).
- **Event-driven**: A requirement triggered by a specific event (`When ..., the system shall ...`).
- **State-driven**: A requirement active while a specific state holds (`While ..., the system shall ...`).
- **Unwanted behavior**: A defensive requirement for error or forbidden conditions (`If ..., then the system shall ...`).
- **Optional feature**: A requirement enabled by configuration (`Where ..., the system shall ...`).

### 4.1 Operating Mode and Safety Rails (Q1)

#### REQ-WS-001: Automated Orchestration via `launchd` Resident Daemon and CLI
- **EARS Pattern**: Ubiquitous
- **Property Category**: Safety
- **Verification Method**: MBT, AST Linter
- **Source Requirement**: Q1
- **Acceptance Scenarios**: `SC-001`
- **Requirement**: The system shall operate as a `launchd` resident daemon and CLI, and during normal operation shall deterministically execute automatic Orca worker assignment, resume instructions, and Merge Queue ejection recovery across the configured repositories.

#### REQ-WS-002: Zero Side Effects in `--dry-run` Mode
- **EARS Pattern**: State-driven
- **Property Category**: Safety
- **Verification Method**: MBT, PBT
- **Source Requirement**: Q1
- **Acceptance Scenarios**: `SC-026`, `SC-047`
- **Requirement**: While `--dry-run` is active, the system shall only emit structured output of assignment, stealing, and escalation decisions (the `DomainEffect` list) and shall execute zero side effects on Orca worker operations, Git worktrees, GitHub updates, or persistent state. `--dry-run` reads no external state (GitHub, host resources, or Orca). Within one scheduling round, the planned output covers at most one decision per repository, counting assignment and stealing together. When the state database file does not exist, the system shall evaluate from the empty initial state without creating the database.

#### REQ-WS-003: Immediate `pause` and `resume`
- **EARS Pattern**: Event-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q1
- **Acceptance Scenarios**: `SC-027`
- **Requirement**: When `worksteal pause` (globally or targeting a specific repository) is received from an operator or the responsible Orca Bot, the system shall immediately halt new task assignments, steal dispatches, and automatic resumes; and when `worksteal resume` is received, the system shall resume automated operation while preserving the consistent state from before the pause.

#### REQ-WS-004: Non-Execution of Destructive Operations
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Safety
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q1, Q9
- **Acceptance Scenarios**: `SC-020`, `SC-021`
- **Requirement**: If a task or recovery procedure involves discarding unsaved diffs, running `git push --force`, deleting branches in a way that destroys history (encompassed under `RestrictedAction::ForcePush`), or removing branch protection, then the system shall not execute that operation and shall transition the target task to `Escalated`.

#### REQ-WS-038: Observe Mode Without Side Effects
- **EARS Pattern**: State-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT, PBT (property: for any sequence of observations, the issued fencing `epoch` counter does not change and no task newly becomes `Assigned`)
- **Source Requirement**: Q1
- **Acceptance Scenarios**: `SC-048`
- **Requirement**: While observe mode is active, the system shall follow the same state transition rules as `--dry-run` and differ only in reading external state: it shall read GitHub state, host resources, and the status of Orca workers; shall incorporate observation results (new tasks from unowned open Issues, and pull request, label, and close observations) into its in-memory state; shall answer `status` on the control socket and serve `/metrics`; and shall emit structured output of the planned assignment and stealing decisions. Decisions that issue a fencing `epoch`, and escalations that accompany such decisions, shall not change the in-memory state: no task newly becomes `Assigned` and no lease is newly issued while observe mode is active. Escalations reached by incorporated transitions (lease expiry or fast failure at the attempt limit, and restricted-action requests) shall change the in-memory state to `Escalated`; the issue-close grace period keeps the task in `AwaitingIssueClose` as `REQ-WS-037` requires. Notifications to the responsible Orca Bot that incorporated transitions produce (including the unclosed-issue warning) shall only be emitted as planned operations and never sent. The system shall execute zero Orca worker starts, stops, or messages, zero Git worktree changes, zero GitHub updates, and zero changes to the contents of the state database (its main file and WAL frames); when the database file does not exist, it shall start from the empty initial state without creating it.

### 4.2 Multi-Repository Isolation and Global Resource Limits (Q2)

#### REQ-WS-005: Single-Daemon Multi-Repository Management and Pool Isolation
- **EARS Pattern**: Ubiquitous
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q2
- **Acceptance Scenarios**: `SC-028`
- **Requirement**: The system shall manage multiple `RepoPool` instances simultaneously within a single daemon, completely isolating worker pools, stealing scope, slot limits, and allowed-model constraints per repository, and prohibiting a worker in one repository from stealing tasks belonging to another repository.

#### REQ-WS-006: Strict Enforcement of Per-Repository Worker Slot Limits
- **EARS Pattern**: Ubiquitous
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q2
- **Acceptance Scenarios**: `SC-002`, `SC-028`, `SC-036`
- **Requirement**: The system shall always guarantee that, in each `RepoPool`, the number of active assigned workers (summed across all existing agent types) never exceeds that repository's `max_workers`, and shall reject any configuration reload (`worksteal reload`) that reduces `max_workers` below the current number of `Busy` workers.

#### REQ-WS-007: Cross-Repository Enforcement of Global Host Resource Limits
- **EARS Pattern**: State-driven
- **Property Category**: Safety
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q2
- **Acceptance Scenarios**: `SC-029`
- **Requirement**: While host-wide `kern.num_files` usage is at or above `global_limits.max_kern_num_files_ratio`, the system shall suppress new task assignments and new worker launches across all repositories.
- **Revision Note**: heavy-queue was retired on 2026-12-15 and heavy checks moved to the CI on GitHub-hosted runners. Only heavy-queue counted concurrent Lean builds and Apalache runs, so the host resource limit is now `kern.num_files` only (Q2 revised by owner decision).

### 4.3 Task Source of Truth and Hybrid Operations (Q3)

#### REQ-WS-008: GitHub Primary Source-of-Truth Sync and DAG Dependency Resolution
- **EARS Pattern**: Event-driven
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q3
- **Acceptance Scenarios**: `SC-001`, `SC-003`, `SC-038`
- **Requirement**: When GitHub Issues, labels, sub-issues, `blocked by` relationships, Open PRs, and Merge Queue state are fetched, the system shall synchronize them into `RepoPool` as the primary source of truth, represent each ordinary standalone Issue as a task with a ULID surrogate key (Core representation `TaskKey { hi: u64, lo: u64 }`) and a single-element `linked_issues = [n]`, keep any task with one or more unresolved external `blocked by` dependencies (`blocked_by_issues`) in the `Blocked` state, and exclude it from assignment until all dependencies are closed.

#### REQ-WS-009: Hybrid Composition of Explicit Local Operations
- **EARS Pattern**: Event-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q3
- **Acceptance Scenarios**: `SC-030`, `SC-037`
- **Requirement**: When `worksteal enqueue` (including grouping multiple Issues into one task such as `worksteal enqueue --repo <repo> --issues 101,102 [--parent-issue 100]` and local enqueues with no linked Issue), `worksteal exclude` (temporary exclusion), or `worksteal reprioritize` (priority override) is received from the responsible Orca Bot or owner, the system shall compose it as a local override layer without destroying GitHub sync results, maintain temporary exclusion as orthogonal flags (`excluded_locally` / `excluded_by_label`) that do not overwrite the task's primary state (`InMergeQueue`, `Escalated`, etc.) so the original state is restored upon un-excluding, and immediately apply overridden priorities.

### 4.4 Two-Stage PR / Merge Queue Observation and Idempotent Convergence (Q4)

#### REQ-WS-010: Unifying Webhooks and Periodic GraphQL Polling into One Idempotent Transition Function
- **EARS Pattern**: Event-driven
- **Property Category**: Eventual Consistency
- **Verification Method**: Quint, MBT, PBT
- **Source Requirement**: Q4
- **Acceptance Scenarios**: `SC-031`, `SC-032`, `SC-046`
- **Requirement**: When an event forwarded from the existing Orca GitHub event integration to the local Webhook receiver (`127.0.0.1`) or a periodic GraphQL polling reconciliation result is received, the system shall normalize both into the common observation type `GitHubObservation` and feed them into the same idempotent state-transition function, converging to the correct latest state by ignoring stale GraphQL snapshots with `fetch_started_at < last_webhook_observed_at`, harmlessly absorbing duplicates, delays, out-of-order deliveries, and late redeliveries after `webhook_dedup` TTL expiration, and self-healing missed Webhooks.
- **Re-fetch on Receipt**: The system shall atomically commit the deduplication mark and the per-delivery targeted re-fetch obligation in the same transaction, and recover unfinished obligations across restarts. A fetch response may complete only the obligations bound to it when issued, committing observation application and obligation completion in the same transaction. If a stale response is discarded, obligations shall be retained until observations at or above the required freshness are confirmed applied for all targets of those obligations. New obligations arriving while a fetch is in flight shall not be completed by the older response. The open/closed state, freshness, and repository membership of each Issue shall be persisted, and failure to apply one target shall not prevent processing other targets. An assigned task without a PR shall retain its assignment and lease even after some or all of its linked Issues close, until an explicit completion report is received.

### 4.5 ForkJoinPool Two-Tier Queues and Work Stealing (Q5)

#### REQ-WS-011: Two-Tier Queue Architecture and Four-Tier Priority Order
- **EARS Pattern**: Ubiquitous
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q5
- **Acceptance Scenarios**: `SC-001`, `SC-004`, `SC-039`
- **Requirement**: The system shall provide each worker with a private `LocalDeque` (holding follow-up fixes, review responses, and derived child tasks for PRs the worker created until they enter the Merge Queue) and a repository-shared `GlobalPriorityQueue`. While promoting unresolved PRs whose dwell time exceeds `stale_pr_threshold_sec` (default 3600 seconds) to `StalePrRecovery`, the system shall prioritize the highest-priority `MergeQueueRecovery` in `GlobalPriorityQueue` first for idle workers, and for all other normal selection shall select first from the worker's own `LocalDeque` and then from `GlobalPriorityQueue` in strict priority order: (1) Merge Queue ejection recovery (`MergeQueueRecovery`) -> (2) PRs/CI/review recovery stale for over 1 hour (`StalePrRecovery`) -> (3) bug fixes (`BugFirst`) -> (4) normal tasks (`Normal`). Within one selection layer, ties are broken by queue order: `MergeQueueRecovery` and the same tier of `GlobalPriorityQueue` take the task enqueued earliest (FIFO), and `LocalDeque` takes its entries from the front.

#### REQ-WS-012: Immediate Worker Release upon Merge Queue Admission
- **EARS Pattern**: Event-driven
- **Property Category**: Eventual Consistency
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q5
- **Acceptance Scenarios**: `SC-005`
- **Requirement**: When the system observes that a PR owned by a worker has been admitted to the GitHub Merge Queue, the system shall transition that task to `InMergeQueue`, release the owning worker's lease back to `Idle`, and make the worker available for the next executable task.

#### REQ-WS-013: Highest-Priority Stealing for Ejected or Errored Merge Queue PRs
- **EARS Pattern**: Event-driven
- **Property Category**: Eventual Consistency
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q5
- **Acceptance Scenarios**: `SC-006`
- **Requirement**: When the system observes that a PR in `InMergeQueue` has been ejected from or errored out of the Merge Queue, the system shall re-enqueue that PR into `GlobalPriorityQueue` at highest priority `MergeQueueRecovery` and steal-assign it with top priority to an idle worker within the same `RepoPool`.

#### REQ-WS-014: Responsibility Transfer for Stopped Workers' Remaining Tasks and Zero Double Assignment
- **EARS Pattern**: Event-driven
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q5
- **Acceptance Scenarios**: `SC-011`
- **Requirement**: When an assigned worker becomes `Faulted` due to heartbeat expiration, quota exhaustion, or abnormal termination, the system shall steal and reassign its in-progress task and remaining `LocalDeque` tasks to idle workers within the same `RepoPool`, and shall guarantee that at no point is a single task simultaneously assigned to multiple active workers.

### 4.6 Composite Heartbeat and Immediate Fault Detection (Q6)

#### REQ-WS-015: Lease Renewal via Composite Heartbeat
- **EARS Pattern**: State-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q6
- **Acceptance Scenarios**: `SC-008`, `SC-009`
- **Requirement**: While an assigned worker's Orca status is `Working` and a process inside the worktree is observed, the system shall not require self-reported heartbeats from the worker and shall automatically renew the worker's lease by advancing `Lease.effective_activity_at` to the current time on each activity observation tick.
- **Revision Note**: With the retirement of heavy-queue on 2026-12-15, `heavy-queue` execution was removed from the renewal signals, leaving only the observation of worktree processes (Q6 revised by owner decision). Without an observed worktree process, the lease is not renewed even while `Working` (`SC-009`).

#### REQ-WS-016: Immediate Fault Detection on Quota Exhaustion and Process Crash (fast-fail)
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q6
- **Acceptance Scenarios**: `SC-007`
- **Requirement**: If quota exhaustion (HTTP 429 or Orca status `QuotaPaused`) or abnormal process termination (`Errored`) is detected on an assigned worker, then the system shall immediately mark that worker as `Faulted` without waiting for the inactivity timeout and move its tasks to stealing candidates.

#### REQ-WS-017: Lease Expiration on Inactivity Threshold and Grace Period Overrun
- **EARS Pattern**: State-driven
- **Property Category**: Eventual Consistency
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q6
- **Acceptance Scenarios**: `SC-010`, `SC-011`
- **Requirement**: While no worktree process exists, when the elapsed time since `effective_activity_at` exceeds the sum of that repository's `heartbeat.inactivity_timeout_sec` (default 900 seconds) and `heartbeat.grace_period_sec` (default 120 seconds), or when `OrcaWorkerStatus::Idle` or `Completed` with no worktree process is observed while `Busy` and the task remains incomplete after `grace_period_sec` or immediate reconciliation, the system shall expire the lease, mark the assigned worker as `Faulted`, and make the task eligible for stealing.
- **Revision Note**: With the retirement of heavy-queue on 2026-12-15, the precondition for expiration changed from "no worktree process and no `heavy-queue` execution" / "no external process" to "no worktree process" (Q6 revised by owner decision).

### 4.7 Split-Brain Prevention (Q7)

#### REQ-WS-018: Issuance and Persistence of Monotonically Increasing Fencing Tokens (`epoch`)
- **EARS Pattern**: Event-driven
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q7
- **Acceptance Scenarios**: `SC-012`
- **Requirement**: When a new task assignment or steal is committed, the system shall issue a monotonically increasing generation number `FencingEpoch` strictly greater than the previous value, atomically persist it to the durable store, and attach it to the new worker.

#### REQ-WS-019: Rejection of Reports, State Updates, and Push Gates Carrying Stale `epoch`
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q7
- **Acceptance Scenarios**: `SC-012`, `SC-013`
- **Requirement**: If a completion report, state update request, or push gate request carrying a stale `epoch` that does not match the task's latest `FencingEpoch` is received, then the system shall unconditionally reject that request and make zero changes to internal state or external artifacts.

#### REQ-WS-020: Stale-Worker Interruption Notice upon Steal Commit
- **EARS Pattern**: Event-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q7
- **Acceptance Scenarios**: `SC-014`, `SC-045`
- **Requirement**: When a task steal is committed and a new `FencingEpoch` is issued, the system shall emit an interruption notice or stop instruction (`InterruptWorker`) to the previous worker. Handover notifications to the responsible Orca Bot shall be delivered only after persisting a successful launch for the same repository, task, and new epoch; if delivery is abandoned or canceled without a launch, it shall not be sent even after a restart.
- **Stop-Failure Notification Target**: When committing a stop command, the system shall pin the responsible notification target active at that moment to the command. Stop-failure notifications and their retries shall be restricted to that pinned target even after deletion, same-name re-registration, or restart. If the saved target is missing, the system shall send to the explicitly configured operator target; if none is configured, it shall persist the notification as unresolved.

### 4.8 Worktree Handover on Stealing (Q8)

#### REQ-WS-021: New Child Worktree Checkout When a Remote PR Exists
- **EARS Pattern**: Event-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q8
- **Acceptance Scenarios**: `SC-006`, `SC-015`
- **Requirement**: When stealing a task that already has a corresponding remote PR, the system shall not touch the previous worker's worktree and shall create a new child worktree for the successor worker checking out the remote PR branch.

#### REQ-WS-022: New Worktree Continuation When No PR Exists but Remote Branch Is Pushed
- **EARS Pattern**: Event-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q8
- **Acceptance Scenarios**: `SC-016`
- **Requirement**: When an assigned worker stops before creating a PR, and the latest changes are already pushed to a remote working branch with no unpushed local diffs, the system shall create a new child worktree for the successor worker and continue from that remote working branch.

#### REQ-WS-023: Preservation of Unpushed Local Diffs (No Silent Discard or Loss)
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Safety
- **Verification Method**: Quint, MBT (transition to `Escalated`, reason, single notification, and diff preservation; the worktree path in the notification body, pinning of target and route at creation time, and holding delivery without consuming attempts are outside the Quint/MBT scope and are verified by Shell integration tests `sc_018_*` and adapter/storage tests)
- **Source Requirement**: Q8
- **Acceptance Scenarios**: `SC-017`, `SC-018`
- **Requirement**: If a stopped task without a PR retains unpushed local diffs (any of uncommitted changes, unpushed commits, untracked files, changes on a detached HEAD, `git stash`, or a branch diverged from remote / missing upstream), then the system shall follow the configured `worktree.unpushed_diff_policy`: it shall hand over the existing worktree only when all necessary and sufficient safety conditions are met (termination of the old worker and all worktree processes confirmed, `.git/index.lock` absent, no rebase/merge/cherry-pick/bisect in progress, and not on a detached HEAD). If any single condition is unmet or uninspectable, or if the policy is `escalate_only`, the system shall transition the task to `Escalated` with a summary indicating unsaved diffs, and shall never silently ignore or discard those diffs. The notification to the responsible Orca Bot in this case shall include the cause summary and the original worktree's absolute path only in the `orca-mail` body sent to the target (`escalation.target_bot`) and route pinned at notification creation time; if the path is unknown, it shall explicitly state unknown rather than guessing. If, at delivery time (including retries), the repository's target or route differs from creation time, the repository has been removed from configuration, the saved target is an unsendable name, or sending fails in a way that cannot rule out an unknown target (rejection or malformed response), then the system shall not reroute to another target/route, shall not rewrite the target name, shall not abandon or mark it delivered, and shall hold it with backoff without consuming retry attempts. Transient failures may be retried with the standard interval and attempt count, but even after exhausting attempts the notification shall be held rather than abandoned. Configuration shall reject unsendable target names. The worktree path shall never be emitted to stdout, stderr, logs, metrics, diagnostic output, subject lines, command arguments, or delivery-abandonment notices. When no PR exists and the state is clean with zero unpushed diffs (`NoPrClean`), the system shall create a new child worktree from the default base branch and start fresh.

### 4.9 Poison-Pill Mitigation and Authorization Boundaries (Q9)

#### REQ-WS-024: Consecutive Failure/Steal Limit, Backoff, and `Escalated` Transition
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q9
- **Acceptance Scenarios**: `SC-019`
- **Requirement**: If the consecutive failure/steal count (`AttemptCount`) for a task or PR increases, then the system shall apply `Cooldown` according to the configured backoff intervals (default `[30, 120, 300]` seconds), and once the count reaches or exceeds `retry.max_attempts` (default 3, configurable), shall immediately transition the task to `Escalated` and notify the responsible Orca Bot with a cause summary.

#### REQ-WS-025: Allowed Automation Scope and Unconditional `Escalated` for Five Restricted Action Categories
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Safety
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q9
- **Acceptance Scenarios**: `SC-020`, `SC-021`
- **Requirement**: The system shall restrict automatic execution to worker launch, continuation/recovery instructions, normal branch work, normal PR updates, and normal queue re-enqueuing; if any of `ForcePush` (including history-destroying branch deletion), `BranchProtectionChange`, `DesignApproval`, `CiWorkflowChangeApproval`, or `ExternalRepoOperation` is requested, then the system shall refuse automatic execution and unconditionally transition the task to `Escalated`.

### 4.10 Separation of Responsibilities with the Responsible Orca Bot (LLM) (Q10)

#### REQ-WS-026: Separation of Deterministic Flow Control from Judgment and Exception Handling
- **EARS Pattern**: Ubiquitous
- **Property Category**: Safety
- **Verification Method**: MBT, AST Linter
- **Source Requirement**: Q10
- **Acceptance Scenarios**: `SC-019`, `SC-021`, `SC-043`
- **Requirement**: The system shall complete ledger maintenance, composite heartbeats, automatic assignment, Merge Queue admission release, ejection stealing, and enforcement of slots, WIP, `bug-first`, and dependencies purely with deterministic logic, and shall delegate all requirements decomposition, design approvals, root-cause judgment for `Escalated` cases, and handling of unclosed Issues after PR merge to the responsible Orca Bot with a cause summary (task ID, history, `epoch`, diff status, failure reason, or list of unclosed Issues).

### 4.11 YAML Configuration Schema Validation and Reload (Q12)

#### REQ-WS-031: Declarative `worksteal.yaml` Configuration and Startup Fail-First Validation
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Safety
- **Verification Method**: PBT, MBT
- **Source Requirement**: Q12
- **Acceptance Scenarios**: `SC-022`, `SC-023`, `SC-024`
- **Requirement**: If `worksteal.yaml` loaded at startup contains syntax errors, unknown keys, missing required fields, type mismatches, out-of-range numeric values, duplicate repositories, or forbidden models intersecting `forbidden_models` patterns, then the system shall not start the daemon and shall immediately exit with a non-zero exit code (Fail-First) after printing an error identifying the violating field path and reason.

#### REQ-WS-032: Atomic Configuration Reload Validation and Retention of Active Config on Failure
- **EARS Pattern**: Unwanted behavior
- **Property Category**: Safety
- **Verification Method**: MBT, PBT
- **Source Requirement**: Q12
- **Acceptance Scenarios**: `SC-025`, `SC-036`
- **Requirement**: If a new `worksteal.yaml` fails schema validation, immutable-field constraints, or invariant checks (such as prohibiting `max_workers` reduction below the current number of `Busy` workers) during a live configuration reload (`worksteal reload` or `SIGHUP`), then the system shall not apply any part of the new configuration, shall atomically retain the currently active valid configuration, and shall record a validation-failure alert and increment the corresponding metric.

### 4.12 Aggregation Rules for 1 Task to Many Issues and 1 Task to 1 PR (Owner Addendum / Issue #9)

#### REQ-WS-034: Representation and Exclusivity of 1-to-Many Issues and 1-to-0..1 PR via ULID Surrogate Key (`TaskKey { hi: u64, lo: u64 }`)
- **EARS Pattern**: Ubiquitous
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q3, Owner Addendum (Issue #9)
- **Acceptance Scenarios**: `SC-037`, `SC-040`, `SC-041`
- **Requirement**: The system shall uniquely manage every task with a ULID surrogate key (external representation in Imperative Shell, SQLite, CLI, and logs is 26-character Crockford Base32 with strict 128-bit range validation plus PBT; internal Functional Core representation is the pure 128-bit integer struct `TaskKey { hi: u64, lo: u64 }`), reject duplicate `TaskKey` registration with `DuplicateTaskKey`, store deduplicated ascending-normalized `linked_issues` (0 or more, uniformly representing parentless multi-Issue groups, parented sub-issue groups, ordinary GitHub-synced single Issues `[n]`, existing-PR recovery tasks, and local tasks without Issues, all without dummy parent Issues), an optional `parent_issue`, and at most one `pr_number` (1 task = 0..1 PR), and reject duplicate ownership of the same `IssueNumber` or duplicate binding of the same `PrNumber` across distinct active (uncompleted) tasks.

#### REQ-WS-035: Full Resolution of `blocked by` Dependencies and Internal Resolution of Intra-Task Self-Dependencies
- **EARS Pattern**: State-driven
- **Property Category**: Invariant
- **Verification Method**: Lean 4, Quint, MBT
- **Source Requirement**: Q3, Owner Addendum (Issue #9)
- **Acceptance Scenarios**: `SC-038`
- **Requirement**: While one or more unresolved external `blocked by` dependencies (Issues not `CLOSED` on GitHub and outside the same task's `linked_issues`) remain for any Issue in a multi-Issue task's `linked_issues`, the system shall keep that task in the `Blocked` state and non-assignable, shall exclude intra-task dependencies contained within the same task's `linked_issues` from `blocked_by_issues` as internally resolved, and shall allow transition to `Queued` only when all external dependencies are `CLOSED`.

#### REQ-WS-036: Highest Priority Inheritance for Multi-Issue Tasks
- **EARS Pattern**: Event-driven
- **Property Category**: Safety
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q3, Q5, Owner Addendum (Issue #9)
- **Acceptance Scenarios**: `SC-039`
- **Requirement**: When a task linked to multiple Issues is synchronized or enqueued, the system shall inherit the highest base priority derived from the labels and attributes of all Issues in `linked_issues` (for example, `BugFirst` if even one Issue matches `bug_first_labels`), apply a local priority override (`override_priority`) when present, and give precedence to higher recovery tiers when `MergeQueueRecovery` or `StalePrRecovery` applies.

#### REQ-WS-037: Post-Merge `CLOSED` Verification for All `linked_issues` and Unclosed-Issue Notification
- **EARS Pattern**: Event-driven
- **Property Category**: Eventual Consistency
- **Verification Method**: Quint, MBT
- **Source Requirement**: Q4, Q10, Owner Addendum (Issue #9)
- **Acceptance Scenarios**: `SC-042`, `SC-043`
- **Requirement**: When the system observes that a task's PR has been merged, it shall verify during reconciliation that all Issues in `linked_issues` are `CLOSED` on GitHub: if all are `CLOSED` (or `linked_issues` is empty), it shall transition the task to `Completed`; if one or more remain open after the grace period (`issue_close_verify_grace_sec`), it shall remain in `AwaitingIssueClose` while emitting a warning notification (`NotifyLieutenant`) listing the unclosed Issues to the responsible Orca Bot, never silently ignoring unclosed Issues.

---

## 5. External Interface Requirements

| Interface | Direction | Protocol / Mechanism | Boundary Constraints & Security Requirements |
| --- | --- | --- | --- |
| GitHub GraphQL API | Out -> In | HTTPS (`gh api graphql` or authenticated client) | Periodic batch reconciliation. Tokens are sourced from environment variables or OS credential stores and never written to YAML or logs. |
| Local Webhook Receiver | In | HTTP over `127.0.0.1` (loopback-only by default) | MVP receives local forwards from the existing Orca GitHub event integration. Enforces shared-secret signature verification, maximum body size limits, and default prohibition of non-loopback exposure. |
| Orca CLI | Out -> In | Local process execution (`orca`) | Worker status inspection, launch, resume, and interruption notices. Timeouts and exit-code checks are mandatory. |
| Git / Worktree | Out -> In | Local process execution (`git`) | Remote PR branch fetch, child worktree creation, and unpushed/uncommitted diff inspection. Prohibits destructive edits to original worktrees and force pushes. |
| Host Resource Monitor | In | macOS `sysctl kern.num_files`, `lsof` (worktree processes) | Read-only. Fails safe (suppresses new assignments) if readings cannot be obtained. |
| Responsible Orca Bot Notification | Out | Orca mail / Orca Bot notification channel | Sends cause summaries on `Escalated` transitions and lists of unclosed Issues after PR merge. Must not include secrets. |
| Prometheus Metrics | Out | HTTP `GET /metrics` (default `127.0.0.1`, any valid IP configurable) | Read-only. Supports direct scraping from `vega-nas` or similar collectors. Must not expose credentials or working diff contents. |
| Persistent Store | In / Out | Local SQLite (WAL mode) | Single-writer invariant, monotonic `epoch` persistence, normalized 26-character ULID primary keys, active Issue/PR uniqueness constraints, and crash recovery. |

---

## 6. Non-Functional and Verification Requirements (Q11, Q12)

#### REQ-WS-027: Pure Rust Constraints on Functional Core and Lean 4 Theorem Proving
- **EARS Pattern**: Ubiquitous
- **Property Category**: Non-functional
- **Verification Method**: Lean 4, AST Linter
- **Source Requirement**: Q11
- **Acceptance Scenarios**: `SC-033`
- **Requirement**: The core domain crate `worksteal-domain` shall completely eliminate I/O, locks, interior mutability, `unsafe`, and floating-point arithmetic, and in Charon / Aeneas extraction and Lean 4 theorem proving shall prove all 7 theorems (zero double assignment, strict slot limit enforcement, stale `epoch` rejection, non-start of blocked dependencies, `Escalated` on retry limit overrun, Issue exclusivity, and PR uniqueness) with zero `sorry`, strictly the 3 standard axioms (`propext`, `Classical.choice`, `Quot.sound`), zero extraction artifact drift, and zero `lake build` warnings.

#### REQ-WS-028: Clean-Room Quint Specification and Four Anti-Vacuity Conditions
- **EARS Pattern**: Ubiquitous
- **Property Category**: Non-functional
- **Verification Method**: Quint, Lean 4
- **Source Requirement**: Q11
- **Acceptance Scenarios**: `SC-033`
- **Requirement**: The system's concurrent state-transition specification shall be authored in Quint (`.qnt`) using a clean-room process without referencing the Rust implementation, and in addition to checking safety and eventual consistency (zero loss of executable tasks) with Apalache, TLC, and Veil -> Lean, shall satisfy all four anti-vacuity conditions (mutant specifications trigger invariant violations, all actions are reachable, an implementation mapping table is maintained, and exploration bounds and limits are documented).

#### REQ-WS-029: MBT, PBT, and `syn` AST Linter Verification of the Imperative Shell
- **EARS Pattern**: Ubiquitous
- **Property Category**: Non-functional
- **Verification Method**: MBT, PBT, AST Linter
- **Source Requirement**: Q11
- **Acceptance Scenarios**: `SC-032`, `SC-033`
- **Requirement**: The system's Imperative Shell (`worksteal-runtime`, `worksteal-cli`) shall pass all gates: 1:1 MBT replay using Quint simulator ITF traces, PBT against malformed YAML, raw Webhook payloads, and GitHub GraphQL JSON, and the independent `syn`-based AST linter (`worksteal-lint`).

#### REQ-WS-030: Prometheus Metrics and Structured Logging
- **EARS Pattern**: Optional feature
- **Property Category**: Non-functional
- **Verification Method**: MBT, AST Linter
- **Source Requirement**: Q11
- **Acceptance Scenarios**: `SC-034`
- **Requirement**: Where `metrics.enabled` is `true`, the system shall expose a Prometheus-format `/metrics` endpoint on the configured `metrics.bind_addr` (default `127.0.0.1`; any valid IP address including explicit LAN/VPN addresses or `0.0.0.0` is allowed), emitting active workers per pool, queue lengths, steal counts, stale `epoch` rejection counts, `Escalated` counts, config reload failure counts, and host resource utilization, while never emitting secrets or token values to either metrics or logs.

#### REQ-WS-033: Crash Resilience and Restart Recovery via Persistent Store
- **EARS Pattern**: Ubiquitous
- **Property Category**: Safety
- **Verification Method**: MBT
- **Source Requirement**: Q1, Q7, Q11
- **Acceptance Scenarios**: `SC-035`, `SC-044`
- **Requirement**: The system shall use a single-writer SQLite WAL store to atomically persist task states (normalized 26-character ULID primary keys), `task_issues` bindings, leases, local overrides, and monotonically increasing `FencingEpoch` values, and after an abnormal daemon exit and `launchd` restart shall never roll back the previous `FencingEpoch` and shall resume reconciliation from a consistent state.
- **Final Authorization Before Launch**: After preparation finishes and right before sending a launch request, the system shall incorporate all accepted changes preceding that linearization point and verify the target, agent, model, authorization, pause state, resource limits, ownership and lease epoch, and valid gate permission against the current configuration. If disallowed, neither the launch request nor any launch attempt shall be consumed. For an initial launch confirmed unsent in local SQLite, the system shall persist sendability before starting the launch request without depending on list reconciliation; on subsequent stop, lost response, or terminal failure, it shall only continue reconciliation or recording. Across restarts, it shall preserve the default hold scope corresponding to the dispatch's origin.
- **Explicit Run Switching and Priority of Old-Run Stops**: Only on the first startup with no Run recorded in the DB shall the current Run be recorded; if the current Run differs from the recorded Run, startup shall be rejected regardless of whether unfinished deliveries exist (exit code `3`). When startup is rejected due to a Run mismatch, reconciliation of old-Run stops shall also be paused in the meantime, and pending stop counts shall be reported separately as "stops awaiting reconciliation in the recorded Run" and "stops with an identified owner in the old Run blocking new launches" without including worktree paths. Upon acknowledgment (`acknowledge-orca-run`), unfinished launches and pending stops with unknown dispatches from the old Run shall be reconciled against the old Run's list; if even one cannot be identified, the entire acknowledgment shall roll back, retaining the old Run binding and stop obligations. Any stop whose old owner was identified during acknowledgment shall retain its original Run and target dispatch until termination is confirmed, blocking new launches across all repositories in the meantime. `doctor` shall report the same judgment as startup and shall never switch Runs based on elapsed time.
- **List Completeness, Unconfirmed Absence, Explicit Confirmation, and `stop_unknown`**: Absence of a delivery's idempotency marker from Orca's list after launch initiation or during old-Run reconciliation (and `absent` from `request-show`) shall not be treated as proof that the worker never started. Reconciliations where the marker is not found, lists with unread pages, or Run mismatches shall be held as `Unconfirmed` without automatic relaunch, notifying the responsible Orca Bot once per hold and cause (excluding transient fetch failures) with the target identifier and re-verification instructions. Transitioning to confirmed-not-started shall be permitted only when an operator who has completed external verification executes the explicit single-key confirmation command (`confirm-not-started`, with no bulk wildcard option, zero side effects under `--dry-run`, structured logging and SQLite audit logging, and idempotent behavior). Furthermore, when `worker-stop` returns `stop_unknown` (unable to prove termination), the system shall not automatically resend `worker-stop` or automatically fall back to `worker-abandon`, and shall instead switch to status monitoring via `worker-show` plus a single notification to the responsible Orca Bot, converging to stop completion only when `worker-show` confirms termination.
- **Recovery on Run Change**: For unfinished deliveries from an old Run, recovery shall be held and no new worker shall be launched while the old worker's existence or termination cannot be reconciled. After reconciliation (or explicit operator confirmation), when the operator makes the task reassignable, the system shall preserve the worktree, perform a single launch for the new epoch, and persist the result. Any worktree reused for recovery shall match the saved path, the previous owner's branch, the current checkout, and Git's registered worktree location. If the Run changes again between confirming old-owner termination and recording the gate, only gate recording shall continue.
- **Delivery During Shutdown**: If a shutdown signal arrives during pre-launch reconciliation, the system shall abort the new launch. If a shutdown signal arrives after launch initiation, the system shall persist any obtained dispatch and gate-recording result, retaining the delivery needed for the next reconciliation if the outcome is unknown. Aborting pre-launch reconciliation shall not consume attempts. If reconciliation during shutdown identifies an existing owner, the system shall retain the dispatch, worktree, and required gate record, and return the unused attempt reservation exactly once. If the marker is not visible in the list after a lost launch response, the system shall continue reconciling with the same delivery key regardless of whether the attempt limit has been reached, and after a restart shall reconcile markers before any new launches to record already-started owners. Including deliveries whose deadlines arrive concurrently, a launch with a lost response shall hold new launches across all pools until reconciliation and required gate recording complete, without consuming attempts for held deliveries. While a dispatch from a normal launch response is already persisted and only gate recording is pending, new launches for the same task and gated follow-up launches shall be held while other non-gated deliveries proceed normally. If a dispatch's origin cannot be verified on restart, the global hold shall remain in effect.

---

## 7. Design and Operational Constraints

1. **Model Usage Constraints**: Do not hardcode specific model names; enforce a generic rule at startup and reload boundaries that rejects any repository whose `allowed_models` intersects its declared `forbidden_models` (optional, default `[]`, case-insensitive glob matching) in `worksteal.yaml`.
2. **Secret Non-Exposure**: Never store GitHub tokens, Webhook secrets, SSH keys, or personal credentials in plaintext in `worksteal.yaml`; restrict configuration to environment variable references or OS credential stores.
3. **Clean-Room Specification Isolation**: Author Stage 1 Quint specifications (`.qnt`) strictly from this document and the Gherkin scenarios; never reverse-engineer specifications from the Rust implementation.
4. **Toolchain Separation**: Because Veil (specification-side Lean) and Aeneas (implementation-side Lean) may require different Lean versions, completely separate their directories, `lean-toolchain` files, and CI jobs.
5. **Single-Writer Constraint**: Concentrate all writes to the persistent store and scheduler state machine into a single event loop within the daemon, prohibiting concurrent writes from multiple processes.

---

## 8. Verification Plan, Formal Verification Limits, and TCB

### 8.1 Verification Layer Responsibilities

| Verification Layer | Scope | Primary Properties Verified | Tools & Methods |
| --- | --- | --- | --- |
| Specification Verification (Formal Model) | Concurrent events, lease expiration, Webhook delay/duplication/reordering, cross-aggregate transitions | Safety, eventual consistency (zero loss of executable tasks) | Quint (`quint run`/`test`), Apalache, TLC, Veil -> Lean 4 |
| Implementation Verification (Functional Core) | Pure state transitions, predicates, and domain primitives in `worksteal-domain` | Invariants, 7 theorems (zero double assignment, strict slot limits, stale `epoch` rejection, blocked dependency non-start, `Escalated` on retry limit, Issue exclusivity, PR uniqueness) | Charon, Aeneas -> Lean 4 (`sorry 0`, 3 standard axioms) |
| Implementation Verification (Imperative Shell) | `worksteal-runtime`, `worksteal-cli`, persistent store, external boundary adapters | 1:1 spec conformance, crash recovery, malformed input resilience, structural rules | Quint ITF MBT replay, PBT (`proptest`, etc.), `worksteal-lint` (`syn` AST linter) |

### 8.2 Four Anti-Vacuity Conditions and Eventual-Consistency Fairness Assumptions

To prevent Quint specifications from becoming vacuous ("zero violations because preconditions are too strict to transition"), the following four conditions are mandatory gates:

1. **Mutant Violation Check**: Create mutant specifications that intentionally break invariants and verify that model checking reliably reports `[violation]`.
2. **Full Action Reachability**: Verify that every defined action is reachable and that concrete Gherkin scenarios are replayable via `quint test`.
3. **Implementation Mapping Table**: Maintain a mapping table between Quint state variables/actions and `worksteal-domain` types/functions in design documents and PRs.
4. **Documented Exploration Bounds and Limits**: Explicitly state Apalache step bounds, TLC finite constants (task count, worker count, repository count), and the limits remaining outside those bounds.

In addition, eventual consistency under `REQ-WS-028` ("zero loss of executable tasks") is checked in TLC under the following temporal predicate and Weak Fairness assumptions:

- **Formal Predicate**: For every executable task `t`, `[] (Executable(t) => <> (Assigned(t) \/ Completed(t) \/ Escalated(t) \/ Excluded(t)))` holds (where `Executable(t)` means `t` is `Queued`, `blocked_by_issues` is empty, and both exclusion flags are `false`).
- **TLC Fairness Assumptions**: (1) Weak fairness is assumed for scheduler evaluation (`schedule_and_steal`), periodic GraphQL reconciliation, and time progression (`tick`); (2) the daemon and target repositories do not remain permanently in `paused`, and global host resources recover from limit-exceeded states in finite time.

### 8.3 Formal Verification Limits and Trusted Computing Base (TCB)

Formal verification is not a silver bullet that eliminates every possible defect. The Trusted Computing Base (TCB) and boundaries of this system are explicitly defined below:

- **TCB Scope**: The Lean 4 kernel and 3 standard axioms (`propext`, `Classical.choice`, `Quot.sound`), the Charon / Aeneas translators, the Rust compiler (`rustc`), Quint / Apalache / TLC / Z3, the SQLite engine, the macOS kernel, and execution hardware.
- **Outside the Proof Boundary**: Network I/O, upstream GitHub API behavior changes, live Orca CLI process behavior, filesystem faults, and whether SRS requirements match the operator's true intent lie outside theorem proving. Additionally, stale-`epoch` rejection at the push gate is enforced via a worktree-local `pre-push` hook invoking `worksteal verify-epoch`, so intentional bypass via `git push --no-verify` is a local process-boundary limit mitigated by defense in depth through GitHub branch protection rules, required CI checks, and Merge Queue. All other out-of-boundary areas are covered by Gherkin acceptance scenarios, ITF 1:1 MBT, boundary PBT, and `--dry-run` / `pause` operational safety rails.

---

## 9. Complete Q1–Q12 + Owner Addendum Traceability Matrix

| Confirmed Requirement | Summary | SRS Requirement IDs | Gherkin Scenario IDs | Verification Layer | Design / Schema References |
| --- | --- | --- | --- | --- | --- |
| Q1 | `launchd` daemon + CLI, `--dry-run`, observe mode, immediate `pause`/`resume`, non-destructive operations | `REQ-WS-001`, `REQ-WS-002`, `REQ-WS-003`, `REQ-WS-004`, `REQ-WS-033`, `REQ-WS-038` | `SC-001`, `SC-020`, `SC-021`, `SC-026`, `SC-027`, `SC-035`, `SC-047`, `SC-048` | Lean 4, Quint, MBT, PBT, AST Linter | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q2 | Multi-repository pool isolation + global host resource limits | `REQ-WS-005`, `REQ-WS-006`, `REQ-WS-007` | `SC-002`, `SC-028`, `SC-029`, `SC-036` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q3 | GitHub primary source-of-truth sync (DAG `blocked by`) + explicit local operations hybrid | `REQ-WS-008`, `REQ-WS-009`, `REQ-WS-034`, `REQ-WS-035`, `REQ-WS-036` | `SC-001`, `SC-003`, `SC-030`, `SC-037`, `SC-038`, `SC-039`, `SC-040`, `SC-041` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q4 | Local Webhook + periodic GraphQL polling unified into one idempotent transition function + post-merge verification | `REQ-WS-010`, `REQ-WS-037` | `SC-031`, `SC-032`, `SC-042`, `SC-043` | Quint, MBT, PBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q5 | ForkJoinPool two-tier queues, Merge Queue admission release, ejection/fault stealing, priority inheritance | `REQ-WS-011`, `REQ-WS-012`, `REQ-WS-013`, `REQ-WS-014`, `REQ-WS-036` | `SC-001`, `SC-004`, `SC-005`, `SC-006`, `SC-011`, `SC-039` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q6 | Composite heartbeat, 429/crash fast-fail, 15 min + 2 min grace lease expiration | `REQ-WS-015`, `REQ-WS-016`, `REQ-WS-017` | `SC-007`, `SC-008`, `SC-009`, `SC-010`, `SC-011` | Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q7 | Two-stage split-brain defense: monotonic `epoch` issuance, stale `epoch` rejection, stale-worker interruption notice | `REQ-WS-018`, `REQ-WS-019`, `REQ-WS-020`, `REQ-WS-033` | `SC-012`, `SC-013`, `SC-014`, `SC-035` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q8 | Three-branch worktree handover and prohibition of silent discard/loss of unpushed diffs | `REQ-WS-021`, `REQ-WS-022`, `REQ-WS-023` | `SC-006`, `SC-015`, `SC-016`, `SC-017`, `SC-018` | Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q9 | Poison-pill 3-attempt limit + backoff, restricted automation scope, unconditional `Escalated` for 5 restricted categories | `REQ-WS-004`, `REQ-WS-024`, `REQ-WS-025` | `SC-019`, `SC-020`, `SC-021` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q10 | Separation of deterministic flow control from responsible Orca Bot (LLM) judgment, exceptions, and unclosed-Issue handling | `REQ-WS-026`, `REQ-WS-037` | `SC-019`, `SC-021`, `SC-042`, `SC-043` | Quint, MBT, AST Linter | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q11 | Two-layer formal verification separation (Lean 4 7 theorems / Quint / MBT / PBT / AST linter / Prometheus) | `REQ-WS-027`, `REQ-WS-028`, `REQ-WS-029`, `REQ-WS-030`, `REQ-WS-033` | `SC-032`, `SC-033`, `SC-034`, `SC-035` | Lean 4, Quint, MBT, PBT, AST Linter | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q12 | Declarative `worksteal.yaml`, startup Fail-First validation, atomic reload retention, PBT | `REQ-WS-031`, `REQ-WS-032` | `SC-022`, `SC-023`, `SC-024`, `SC-025`, `SC-036` | PBT, MBT | [config-schema.md](../design/config-schema.md) |
| Owner Addendum (Issue #9) | ULID surrogate key (`TaskKey { hi, lo }`), 1 task to many Issues / 0..1 PR, Issue exclusivity & PR uniqueness, full dependency resolution, highest priority inheritance, post-merge all-`CLOSED` verification | `REQ-WS-034`, `REQ-WS-035`, `REQ-WS-036`, `REQ-WS-037` | `SC-037`, `SC-038`, `SC-039`, `SC-040`, `SC-041`, `SC-042`, `SC-043` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
