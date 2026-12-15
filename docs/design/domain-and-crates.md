# Domain Model and Crate Boundary Design: `worksteal`

> Language: **English** | [日本語](domain-and-crates.ja.md)

- Target repository: `https://github.com/ideo-plus/worksteal`
- Related issues: `https://github.com/ideo-plus/worksteal/issues/2`, `https://github.com/ideo-plus/worksteal/issues/9` (parent issue: `https://github.com/ideo-plus/worksteal/issues/1`)
- Upstream requirements specification: [docs/spec/srs.md](../spec/srs.md)
- Configuration schema specification: [docs/design/config-schema.md](config-schema.md)

---

## 1. Crate Structure and Dependency Direction

This system separates the Functional Core (pure domain layer) from the Imperative Shell (side effects, runtime execution, and verification tools) across physical crate boundaries. Dependencies are allowed only in one direction from Shell to Core, structurally preventing Core from depending on external crates or OS resources.

```mermaid
flowchart TB
    CLI["worksteal-cli\n(CLI / launchd entrypoint / verify-epoch / --dry-run output)"]
    RT["worksteal-runtime\n(Imperative Shell: single event loop / boundary parsers & interning / ports & adapters / SQLite WAL)"]
    DOM["worksteal-domain\n(Functional Core: pure Rust, integer keys, no String / Charon & Aeneas Lean 4 extraction target)"]
    LINT["worksteal-lint\n(syn AST linter / CI static gate)"]

    CLI --> RT
    CLI --> DOM
    RT --> DOM
    LINT -. "AST inspection (no dependency)" .-> DOM
    LINT -. "AST inspection (no dependency)" .-> RT
    LINT -. "AST inspection (no dependency)" .-> CLI
```

| Crate | Role | Allowed Dependencies | Verification |
| --- | --- | --- | --- |
| `worksteal-domain` | Integer keys and domain value types, aggregates (`RepoPool` granularity), state machines, and pure decision logic for scheduling, work stealing, heartbeats, fencing, and authority boundaries | `core` / `alloc` (no I/O, no `String` subset only) | Charon / Aeneas -> Lean 4 (7 theorems, `sorry 0`), unit tests, `worksteal-lint` |
| `worksteal-runtime` | Single event loop, `worksteal.yaml` loader and boundary validation (`owner/repo`, `WorkerId`, ULID generation and bidirectional 26-character Crockford Base32 <-> `TaskKey { hi, lo }` conversion, forbidden-model checks, string <-> integer key interning), SQLite WAL persistence (including Transactional Outbox), port traits, and external adapters | `worksteal-domain`, async runtime, SQLite, HTTP/YAML parsers | Quint ITF 1:1 MBT, PBT (YAML / Webhook / GraphQL JSON / ULID boundaries), `worksteal-lint` |
| `worksteal-cli` | Executable `worksteal`. 20 subcommands (`lexopt 0.3.2`, one parser file per subcommand): `daemon` (`--observe` / `--dry-run`), management subcommands (`enqueue` [bundled multi-issue enqueue `--issues 101,102 [--parent-issue 100]`] / `exclude` / `unexclude` / `reprioritize` / `complete-task` / `recover-task` / `pause` / `resume` / `reload` / `status` [`--offline` reads the DB read-only]), worker and hook fencing subcommands (`verify-epoch` / `report-complete` / `report-status [--request-action]`), and operational utilities (`validate-config` / `doctor` / `launchd-plist` [`--path` required] / `acknowledge-orca-run` [offline recovery after stopping on `orca_run_changed`: while the daemon is stopped, verifies absence or exit of prior workers and worktree state, then records the current Run and audit event once all entries are settled and retries any required gate recording] / `confirm-not-started` / `events` [reads audit rows read-only]). Exit codes: `0` success, `1` domain rejection, `2` configuration error, `3` runtime environment error (daemon absent, expired, version mismatch, `DryRun`), `64` usage error. All output writes to a `Write` argument. | `worksteal-runtime`, `worksteal-domain`, `lexopt` | Real-binary E2E tests (`tests/e2e/`: SC-026 dry-run, SC-027 pause/resume, SC-034 secret non-exposure, exit codes, `verify-epoch` from pre-push guard [`--dry-run` and default production socket], `plutil -lint`, `doctor` happy path, `acknowledge-orca-run` recovery, end-to-end `report-status --request-action` / `recover-task` / `unexclude`), SC-033 required gate wiring tests, `worksteal-lint` |
| `worksteal-lint` | Custom AST linter built on `syn`. Mechanically enforces Functional Core constraints (including Aeneas compatibility constraints) and repository design conventions in CI | Parsing crates such as `syn` and `walkdir` only | Positive and negative tests of the linter itself (confirming violating code is reliably caught) |

**Verification chain as of Stage 3e-2 (Issue #47):** Each of the 43 scenarios SC-001 through SC-043 links to at least one Quint test `run scNNN...Test` (grouping multiple scenarios by name such as `sc008And009...` or `sc012To014...`) or Rust test function `sc_NNN_...`. `scripts/docs_consistency/sc_test_mapping.py` mechanically checks this mapping as part of `check_docs_consistency.py`, rejects tests naming nonexistent scenario IDs, and requires Rust tests for scenarios listed as outside the Quint model in `verification/quint/README.md` (SC-022, SC-023, SC-024, SC-033, SC-034). Negative control tests for the checker live in `scripts/tests/` and run in `check_pr.sh` and the CI Docs job. For SC-035, prior-owner verification on Run change, worktree and delivery settlement, and Orca call boundaries while stopped are verified by Shell tests using real SQLite and mock Orca adapters, as the existing Quint model does not cover this path. For SC-018, Quint and MBT verify only the transition to `Escalated`, reason, single notification, and diff preservation; the worktree path in the notice body, pinning the destination and channel at creation time, and holding delivery without consuming retry attempts are verified by Shell tests (`tests/shell/sc018_notice_scenarios.rs` and `sc_018_*` in `tests/orca_adapter.rs`, per `verification/quint/README.md` Section 3.3). The two rows for 429 and quota-paused in SC-007 are verified in domain, MBT, and mock tests and are not detected by the real adapter because Orca has no false-positive-free signal source for them (Design N3).

---

## 2. Functional Core (`worksteal-domain`) Design

### 2.1 Charon / Aeneas Compatibility Constraints

`worksteal-domain` is extracted to LLBC via Charon and automatically translated into pure Lean 4 functions via Aeneas (`REQ-WS-027`). The entire crate enforces the following constraints, mechanically checked by `worksteal-lint`:

1. **No I/O or environment dependencies:** `std::io`, `std::fs`, `std::net`, `std::process`, `std::env`, and `std::time::SystemTime` / `Instant` are prohibited. Callers pass all timestamps explicitly as `TimestampSecs` values.
2. **No string types or string operations:** `alloc::string::String`, `str`, `to_ascii_lowercase`, `contains`, `split`, and similar string operations break Charon / Aeneas standard three-axiom translation and are prohibited throughout `worksteal-domain`. Identifiers use only opaque integer keys and pure integer structs or wrappers (`RepoKey(u32)`, `WorkerKey(u32)`, `TaskKey { hi: u64, lo: u64 }` [128-bit ULID representation], `IssueNumber(u64)`, `PrNumber(u64)`). Format validation for `owner/repo`, ASCII validation for `WorkerId`, ULID generation and strict validation (26-character Crockford Base32 with leading character `'0'..='7'` for the 128-bit range), `ModelName` forbidden-model checks, and bidirectional string <-> integer key interning live in the Imperative Shell (`worksteal-runtime` boundary parsers plus PBT).
3. **No locks, synchronization primitives, or interior mutability:** `Cell`, `RefCell`, `UnsafeCell`, `Mutex`, `RwLock`, `Atomic*`, `Rc`, and `Arc` are prohibited. State updates use exclusive mutable references `&mut self`, delegated to Aeneas borrow translation.
4. **No `unsafe`:** The crate root declares `#![forbid(unsafe_code)]`, with no FFI or raw pointers.
5. **No floating-point arithmetic:** `f32` and `f64` are prohibited. Ratios such as `kern.num_files` utilization are represented in parts per thousand using `Permille` (`u16`, `0..=1000`).
6. **Static dispatch, explicit index loops, and single `&mut RepoPool` granularity:** `dyn Trait`, higher-order closures, `Iterator` combinators (such as `.iter().any()`), and high-level slice operations that use `unsafe` or closures internally (`slice::sort`, `sort_unstable`, `Vec::dedup`, `slice::binary_search`, `slice::contains`, and similar) are prohibited. Set operations live in small helper functions using explicit index `while` loops over immutable slices (`normalize_issue_list` [insertion sort plus adjacent deduplication], `has_common_issue` [two-pointer scan], `filter_internal_blockers`, `all_issues_closed`). All exclusivity checks complete in a read-only phase before any array mutation such as `pool.tasks.push(...)`, keeping Aeneas borrow translation and Lean 4 lemma decomposition clean. Transition functions targeted by Lean 4 proofs take a single `&mut RepoPool` at flat granularity, and `RetryPolicy` and `HeartbeatPolicy` are passed as per-repository immutable references rather than duplicated inside each `Task`.
7. **Checked integer arithmetic:** `FencingEpoch` increments, backoff timestamp calculations, and slot counting use `checked_add`, `checked_sub`, or `saturating_add` so arithmetic overflow cannot panic or wrap around.
8. **Pure data inputs and outputs (Command / Event / Effect):** External inputs enter as `DomainCommand`, state-change facts are emitted as `DomainEvent`, and requested side effects are returned as pure `DomainEffect` data.

### 2.2 Domain Value Objects

#### Functional Core (`worksteal-domain`) Value Objects (All Integer and Enum Based)

| Type | Internal Representation | Invariants and Construction Checks | Requirements |
| --- | --- | --- | --- |
| `RepoKey` | `u32` | Opaque repository integer key (`>= 1`, issued by the `worksteal-runtime` intern table) | `REQ-WS-005` |
| `TaskKey` | `struct { hi: u64, lo: u64 }` | Pure integer representation of a 128-bit ULID (high 64 bits and low 64 bits). Lexicographic order on `(hi, lo)` matches ULID chronological order. Shell representation is 26-character Crockford Base32. Duplicates return `Err(DomainError::DuplicateTaskKey)` | `REQ-WS-008`, `REQ-WS-009`, `REQ-WS-033`, `REQ-WS-034` |
| `IssueNumber` | `u64` | Simple integer wrapper for a GitHub issue number (`>= 1`) | `REQ-WS-008`, `REQ-WS-034`, `REQ-WS-035`, `REQ-WS-036`, `REQ-WS-037` |
| `PrNumber` | `u64` | Simple integer wrapper for a GitHub PR number (`>= 1`) | `REQ-WS-012`, `REQ-WS-034`, `REQ-WS-037` |
| `WorkerKey` | `u32` | Opaque worker integer key (`>= 1`, issued by the `worksteal-runtime` intern table) | `REQ-WS-005` |
| `FencingEpoch` | `u64` | `>= 1`. Monotonically incremented by `checked_next()`; returns an error at `u64::MAX` | `REQ-WS-018`, `REQ-WS-019` |
| `MaxWorkers` | `u16` | Bounded positive integer in `1..=64` | `REQ-WS-006` |
| `DurationSecs` | `u64` | Non-negative seconds (timeout values enforce `>= 1` via a separate constructor) | `REQ-WS-017`, `REQ-WS-024` |
| `TimestampSecs` | `u64` | Pure UNIX epoch seconds. Comparisons and differences use checked arithmetic | `REQ-WS-015`, `REQ-WS-017` |
| `Permille` | `u16` | `0..=1000` (`500` = 50.0%) | `REQ-WS-007` |
| `RetryLimit` | `u8` | `1..=10` (default `3`) | `REQ-WS-024` |
| `AttemptCount` | `u8` | `0..=u8::MAX`. Increments use `saturating_add(1)`; reaching the limit transitions safely to `Escalated` | `REQ-WS-024` |
| `PriorityTier` | `enum { MergeQueueRecovery = 0, StalePrRecovery = 1, BugFirst = 2, Normal = 3 }` | Lower numeric value means higher priority (strict total order) | `REQ-WS-011` |
| `RestrictedAction` | `enum { ForcePush, BranchProtectionChange, DesignApproval, CiWorkflowChangeApproval, ExternalRepoOperation }` | Exhaustive enum of the five restricted-action categories (`ForcePush` includes history-destroying branch deletion) | `REQ-WS-004`, `REQ-WS-025` |
| `WorktreeState` | `enum { HasExistingPr { pr_number: PrNumber }, NoPrWithPushedBranch, NoPrWithUnpushedLocalDiff, NoPrClean }` | Exhaustive enum of the three worktree handover branches plus the clean state | `REQ-WS-021` to `REQ-WS-023` |
| `WorktreePolicy` | `enum { HandoverOrEscalate, EscalateOnly }` | Policy when unpushed local diffs remain | `REQ-WS-023` |
| `OrcaWorkerStatus` | `enum { Working, Idle, Completed, Errored, QuotaPaused }` | Exhaustive enum of Orca worker states | `REQ-WS-015`, `REQ-WS-016` |

#### Imperative Shell (`worksteal-runtime`) Boundary String Validation Types and Interning

- `TaskUlid`: Strictly validates 26 characters, the Crockford Base32 alphabet, and the 128-bit range with leading character `'0'..='7'` (covered by PBT), converting between normalized uppercase ULID strings generated from `Clock` plus a monotonic RNG and `TaskKey { hi: u64, lo: u64 }`.
- `MonotonicUlidGenerator`: Uses the high 48 bits for millisecond timestamp and the low 80 bits for randomness from `getrandom`. If the timestamp is less than or equal to the previous timestamp, it adds 1 to the random part to enforce strict monotonicity. Overflow of the random part fails fast with `MonotonicOverflow`. On restart, it resumes from the existing maximum `TaskKey`. The external `ulid` crate is not used.
- `RepoId` (`owner/repo` format validation) <-> `RepoKey(u32)`.
- `WorkerId` (1 to 128 bytes of printable ASCII identifier validation) <-> `WorkerKey(u32)`.
- `KeyInternTable`: Bidirectional mapping for `RepoId <-> RepoKey` and `WorkerId <-> WorkerKey`. New keys are allocated as existing max + 1, and `WorkerKey` is unique across all pools. Owned by `CoreGateway`.
- `ModelName`: Generic validation that rejects with `CFG_FORBIDDEN_MODEL` when a repository's `forbidden_models` patterns (optional, default `[]`) intersect with `allowed_models` under case-insensitive glob matching. No specific model names are hardcoded.

### 2.3 Aggregates, Entities, and State Machines

#### Core Aggregates and Entities

- **`SchedulerState`** (root aggregate for multi-repository coordination):
  - `pools: Vec<RepoPool>` (`RepoKey` is unique; `WorkerKey` is unique across pools)
  - `host_budget: GlobalHostBudget`
  - `global_paused: bool`
  - `next_epoch: FencingEpoch`
- **`RepoPool`** (repository isolation boundary and Lean 4 proof unit):
  - `repo_key: RepoKey`
  - `max_workers: MaxWorkers`
  - `slots: Vec<WorkerSlot>` (length is always `<= max_workers`)
  - `global_queue: GlobalPriorityQueue`
  - `tasks: Vec<Task>`
  - `paused: bool`
- **`Task`** (unified entity for 1 task to many issues, and 1 task to 0..1 PR):
  - `key: TaskKey`: Pure 128-bit ULID integer struct `TaskKey { hi: u64, lo: u64 }`. External representation in Shell, SQLite, CLI, and logs is a 26-character Crockford Base32 ULID.
  - `linked_issues: Vec<IssueNumber>`: Deduplicated, ascending-sorted set of linked issues. Uniformly represents parentless multi-issue bundles, parent-backed sub-issue bundles, single issues (`linked_issues = [n]` during normal GitHub auto-sync), existing-PR-originated recovery tasks, and local tasks with no linked issues, without dummy parent issues.
  - `parent_issue: Option<IssueNumber>`: Optional reference when a parent issue exists; never required.
  - `pr_number: Option<PrNumber>`: 1 task = 0..1 PR.
  - `blocked_by_issues: Vec<IssueNumber>`: Deduplicated, ascending-sorted set of unresolved `blocked by` dependency issues across all issues in `linked_issues`. Any issue already contained in the same task's `linked_issues` is treated as self-contained and excluded from `blocked_by_issues`.
  - `state: TaskState`, `priority: PriorityTier`, `override_priority: Option<PriorityTier>`.
  - `excluded_locally: bool`, `excluded_by_label: bool`: Orthogonal temporary exclusion flags that do not overwrite the primary `state`.
  - `pr_updated_at: Option<TimestampSecs>`, `pr_merged_at: Option<TimestampSecs>` (records local `Clock` observation time `now`), `unclosed_issue_notified: bool` (tracks post-merge `linked_issues` closure verification and duplicate-notification suppression).
  - `active_lease: Option<Lease>`, `retry: RetryTracker`, `last_webhook_observed_at: Option<TimestampSecs>`, `last_github_updated_at: Option<TimestampSecs>`, `last_observed_github_state: Option<ObservedGitHubState>` (the last applied observation state at `last_github_updated_at`, enabling same-second rank comparison independent of `TaskState` so delayed redeliveries after ejection are absorbed idempotently; reset together with `pr_updated_at` on PR relinking without carrying over the old PR's `pr_merged_at` or `unclosed_issue_notified`). Replacing a linked PR happens only through an explicit `link_pr_to_task` call; observations for a PR different from the linked PR, including delayed observations for a former PR, are discarded. Relinking to another PR while a task is `InMergeQueue` or `AwaitingIssueClose` is rejected.
- **`WorkerSlot`**:
  - `worker_key: WorkerKey`, `state: WorkerSlotState`, `current_task: Option<TaskKey>`, `local_deque: LocalDeque`.
- **`LocalDeque`**: Bounded per-worker queue for follow-up fixes, review responses, and derived child tasks.
- **`GlobalPriorityQueue`**: Bounded priority queue dequeuing in ascending `PriorityTier` order, FIFO within the same tier.
- **`Lease`**: `worker_key: WorkerKey`, `task_key: TaskKey`, `epoch: FencingEpoch`, `effective_activity_at: TimestampSecs`, `grace_deadline: Option<TimestampSecs>`.
- **`RetryTracker`**: `attempts: AttemptCount`, `next_retry_at: Option<TimestampSecs>` (`limit` and `backoff_secs` are passed externally as per-repository `&RetryPolicy`). `attempts` resets to `0` on normal completion (`Completed`) or manual recovery by the responsible Orca Bot, and increments with `saturating_add(1)` on failure.
- **`RetryPolicy`** (per-repository): `limit: RetryLimit`, `backoff_secs: Vec<DurationSecs>` (`backoff_secs.len() >= limit - 1`).
- **`ExternalEscalationCause`**: Escalation causes passed in by the Shell from external decisions (`RestrictedAction(RestrictedAction)` or `UnpushedDiffUnsafe`). `escalate_task` accepts this type instead of `EscalationReason` directly so the Shell cannot forge `PoisonPill` or `UnclosedIssuesAfterMerge`.
- **`DomainError` variants at the `SchedulerState` layer**: `RepoHasBusyWorkers` (request to remove a repository that still has `Busy` workers) and `PoolNotWellFormed` (pool passed to `add_pool` fails `WellFormed`).
- **`GlobalHostBudget`**: `kern_num_files_ratio_permille: Permille`, `max_kern_num_files_permille: Permille`, `active_lean_builds: u16`, `max_lean_builds: u16`, `active_apalache_runs: u16`, `max_apalache_runs: u16`. Reaching any limit halts new task assignments and worker launches across all repositories (`REQ-WS-007`).

#### `LocalDeque` Lifecycle Rules

1. **Enqueue condition:** Follow-up fixes, review responses, and derived child tasks for a worker's active PR (before Merge Queue admission) are pushed onto that worker's `LocalDeque`. While queued there, their `TaskState` is `Queued` (or `Blocked` if dependencies remain unresolved), and they are never simultaneously present in `GlobalPriorityQueue`. As an exception, a task escalated by `escalate_task` remains in `LocalDeque` (ineligible for selection); when `recover_escalated_task` returns it to `Queued`, `requeue_runnable_task` keeps it in `LocalDeque` without duplicating it (or moves it to `GlobalPriorityQueue` if its priority is `MergeQueueRecovery`), and `complete_escalated_task` removes it from all `LocalDeque` queues.
2. **Selection priority:** When choosing the next task for an idle worker, if `GlobalPriorityQueue` holds any `MergeQueueRecovery` task, that task takes top priority. Otherwise, the worker checks the front of its own `LocalDeque` (runnable and not excluded); if empty, it pulls from `GlobalPriorityQueue` in order `StalePrRecovery` -> `BugFirst` -> `Normal`.
3. **On PR `InMergeQueue` admission:** The worker's lease is released and its slot returns to `Idle`. Unstarted derived child tasks in its `LocalDeque` stay as next-task candidates for that worker or are promoted to `GlobalPriorityQueue` when another `Idle` worker exists in the same `RepoPool` to enable parallel work.
4. **On `Faulted`:** The worker's active task and all remaining tasks in its `LocalDeque` are detached and moved to `GlobalPriorityQueue` so idle workers in the same `RepoPool` can steal them.

#### Multi-Issue Aggregation Rules (`REQ-WS-034` to `REQ-WS-037`)

1. **Unified four-pattern representation and normalization:** Every `Task` carries a ULID surrogate key (26-character Crockford Base32 in Shell; `TaskKey { hi: u64, lo: u64 }` in Core), a deduplicated ascending `linked_issues: Vec<IssueNumber>`, and an optional `parent_issue: Option<IssueNumber>`. This uniformly represents (a) parentless multi-issue bundles, (b) parent-backed sub-issue bundles, (c) single issues (`linked_issues = [n]` during normal GitHub auto-sync), and (d) existing-PR-originated recovery tasks (`pr_number = Some(p)`, with `linked_issues` set to the PR's linked issues or empty) without dummy parent issues. Both bundled enqueueing (`worksteal enqueue --repo <repo> --issues 101,102 [--parent-issue 100]`) and local tasks without issues (`linked_issues = []`) share this structure.
2. **Dependency resolution (`blocked_by_issues`):** `blocked by` dependencies from all issues in `linked_issues` are aggregated, excluding any issue contained within the same task's `linked_issues` as an internal self-dependency. As long as at least one external dependency remains not `CLOSED` on GitHub, `blocked_by_issues` is non-empty and the task stays `Blocked`. It becomes eligible for `Queued` only when all dependencies are `CLOSED` (or internal to the task).
3. **Priority inheritance:** A task's base `priority` inherits the highest priority across the labels and attributes of all issues in `linked_issues` (for example, if even one issue matches `bug_first_labels`, the task gets `BugFirst`). A local `override_priority` overrides the base priority, and `MergeQueueRecovery` or `StalePrRecovery` takes precedence above both.
4. **Post-merge issue closure verification:** When a PR merge is observed or a worker reports completion, if `linked_issues` is empty or all linked issues are `CLOSED`, the task transitions immediately to `Completed`. If one or more linked issues remain open, the task transitions to `TaskState::AwaitingIssueClose`, records the local `Clock` observation time `now` in `pr_merged_at = Some(now)`, and transitions to `Completed` once reconciliation confirms all linked issues are `CLOSED`. If one or more issues remain open at or after `now >= pr_merged_at.saturating_add(issue_close_verify_grace_sec)`, the domain emits `NotifyLieutenant` to the responsible Orca Bot listing the unclosed issues and sets `unclosed_issue_notified = true`, preventing both silent omission and duplicate alerts.

#### `TaskState` State Transition Table

While `excluded_locally || excluded_by_label` is `true`, a task is ineligible for new assignment or stealing, but its primary `TaskState` is preserved and automatically resumes when the exclusion is lifted.

| Current State | Trigger / Event | Guard Condition | Next State | Main `DomainEffect` |
| --- | --- | --- | --- | --- |
| `Blocked` | `GitHubObservation` sync | `blocked_by_issues` is empty (all external dependencies `CLOSED`; internal issues excluded) | `Queued` | None |
| `Queued` | `GitHubObservation` sync | One or more unresolved external `blocked_by_issues` added | `Blocked` | None |
| `Queued` | Periodic stale PR check | Related PR inactivity exceeds `stale_pr_threshold_sec` | `Queued` (promoted to `StalePrRecovery`) | None |
| `Queued` | Scheduling evaluation | Free slot (`Busy < max_workers`), `!paused`, not excluded, host budget available, `blocked_by_issues.is_empty()` | `Assigned` | `SpawnWorker` or `ResumeWorker` (new `epoch`) |
| `Assigned` | PR Merge Queue admission (`GitHubObservation`) | Observed `pr_number` matches the task's `pr_number` and respects observation ordering (`FencingEpoch` is not required because GitHub events do not carry it) | `InMergeQueue` | Release lease (`WorkerSlot` -> `Idle`) |
| `Assigned` | Worker completion report | `verify_fencing` passes (`active_lease == Some(l)` and `l.epoch == reported_epoch`) and no unclosed `linked_issues` remain (confirmed via `closed_issues`) | `Completed` | Release lease (`WorkerSlot` -> `Idle`), reset `attempts = 0` |
| `Assigned` | Worker completion report | `verify_fencing` passes and one or more `linked_issues` remain unclosed | `AwaitingIssueClose` | Release lease (`WorkerSlot` -> `Idle`), `pr_merged_at = Some(now)`, `unclosed_issue_notified = false` |
| `Assigned` | Direct PR merge observation (`GitHubObservation`) | Observed `pr_number` matches; `linked_issues` is empty or all `CLOSED` | `Completed` | Release lease (`WorkerSlot` -> `Idle`), reset `attempts = 0` |
| `Assigned` | Direct PR merge observation (`GitHubObservation`) | Observed `pr_number` matches; one or more `linked_issues` remain unclosed | `AwaitingIssueClose` | Release lease (`WorkerSlot` -> `Idle`), `pr_merged_at = Some(now)`, `unclosed_issue_notified = false` |
| `Assigned` | Failure / heartbeat expiry / fast-fail | `attempts.saturating_add(1) < retry_policy.limit` | `Cooldown` | `InterruptWorker` (old worker), set backoff (`backoff_secs[attempts - 1]`) |
| `Assigned` | Failure / heartbeat expiry / fast-fail | `attempts.saturating_add(1) >= retry_policy.limit` | `Escalated` | `InterruptWorker`, `NotifyLieutenant` |
| Any state except `Completed` and `Escalated` | Restricted action (5 categories) or unsafe unpushed diff (`escalate_task`) | Unconditional | `Escalated` | `InterruptWorker` (if an active lease exists; releases lease and returns slot to `Idle`), `NotifyLieutenant` (cause summary). Leaves `attempts` and `next_epoch` unchanged, sets `next_retry_at = None`, removes from `GlobalPriorityQueue` (remains in `LocalDeque` as non-selectable; kept in `LocalDeque` on recovery and removed from `LocalDeque` on completion) |
| `InMergeQueue` | Merge Queue merge completion | Observed `pr_number` matches; `linked_issues` is empty or all `CLOSED` | `Completed` | Reset `attempts = 0` |
| `InMergeQueue` | Merge Queue merge completion | Observed `pr_number` matches; one or more `linked_issues` remain unclosed | `AwaitingIssueClose` | `pr_merged_at = Some(now)`, `unclosed_issue_notified = false` |
| `InMergeQueue` | Merge Queue ejection / error | `attempts.saturating_add(1) < retry_policy.limit` | `Cooldown` (then `Queued` with `MergeQueueRecovery`) | Set backoff (or `Queued` immediately if configured for zero backoff) |
| `InMergeQueue` | Merge Queue ejection / error | `attempts.saturating_add(1) >= retry_policy.limit` | `Escalated` | `NotifyLieutenant` |
| `AwaitingIssueClose` | `GitHubObservation` / `verify_merged_issue_closures` | All `linked_issues` are `CLOSED` on GitHub | `Completed` | Reset `attempts = 0`, `unclosed_issue_notified = false` |
| `AwaitingIssueClose` | `GitHubObservation` / `verify_merged_issue_closures` | One or more unclosed and `now >= pr_merged_at.saturating_add(issue_close_verify_grace_sec)` and `!unclosed_issue_notified` | `AwaitingIssueClose` (`unclosed_issue_notified = true`) | `NotifyLieutenant` (unclosed-issue alert with unclosed issue list, `TaskKey`, `PrNumber`) |
| `AwaitingIssueClose` | Manual completion by responsible Orca Bot (`complete_awaiting_task_manually`) | None | `Completed` | Reset `attempts = 0`, `unclosed_issue_notified = false` |
| `Cooldown` | Time advance (`tick_cooldown`: `now >= next_retry_at`) | `blocked_by_issues.is_empty()` / non-empty | `Queued` / `Blocked` | None |
| `Escalated` | Manual recovery by responsible Orca Bot (`recover_escalated_task`) | None | `Queued` / `Blocked` | Reset `attempts = 0`; if `Queued`, re-enqueue via `requeue_runnable_task` (without duplicating if still in `LocalDeque`) |
| `Escalated` | Manual completion by responsible Orca Bot (`complete_escalated_task`) | None | `Completed` | Reset `attempts = 0`, `unclosed_issue_notified = false`, remove from `GlobalPriorityQueue` and all `LocalDeque` queues |

`Escalated` tasks are never moved by GitHub observations (consistent with Quint's `noRestrictedAutoActionInv`). Direct Merge Queue entrypoints (`on_merge_queue_entered` and `on_merge_queue_merged`) discard the event as `ObservationIgnored` without modifying the pool. `apply_github_observation` for `Open`, `InMergeQueue`, `Merged`, and `Ejected` synchronizes only metadata and dependencies (`blocked_by_issues`) while preserving the `Escalated` state and absence of a lease. This ensures newly arrived external dependencies are recorded before `recover_escalated_task`, preventing tasks with unresolved blockers from entering `Queued` (`REQ-WS-008`). If an `Escalated` task's PR is merged manually, the responsible Orca Bot closes it via `complete_escalated_task`. This prioritizes the `noRestrictedAutoActionInv` prohibition on automatic un-escalation over `REQ-WS-037` auto-completion; displaying and warning about unclosed issues during manual completion is the responsibility of the Stage 3c/3e Shell and CLI.

#### `WorkerSlotState` State Transition Table

| Current State | Trigger | Next State | Notes |
| --- | --- | --- | --- |
| `Idle` | Task assignment / work stealing | `Busy` | Grants `Lease` (`effective_activity_at = now`) and a new `FencingEpoch` |
| `Busy` | PR Merge Queue admission, direct PR merge observation, or completion report (`verify_fencing` passes) | `Idle` | Releases `Lease`; slot is available for the next task |
| `Busy` | Composite heartbeat expiry, fast-fail (429 / `QuotaPaused` / `Errored`), or confirmed idle/completed abandonment with no external process | `Faulted` | Moves active task and remaining `LocalDeque` tasks to `GlobalPriorityQueue` |
| `Busy` | `pause` command (waiting for active task completion) | `Draining` | Stops new assignments |
| `Faulted` | Health recovery / re-registration | `Idle` | Cleared and reusable |

#### Composite Heartbeat Evaluation Rules (`REQ-WS-015` to `REQ-WS-017`)

1. **Fast-fail (immediate `Faulted`):** Observing `OrcaWorkerStatus::QuotaPaused` (including 429) or `Errored` immediately marks the slot `Faulted` regardless of elapsed time (429 under `QuotaPaused` is not observed by the real adapter because `worker-show` has no false-positive-free signal source; it is verified in domain, MBT, and mock tests per Design N3).
2. **Lease extension on forward activity:** On any tick that observes `OrcaWorkerStatus::Working` together with an active worktree process (`extend_on_worktree_process`) or `heavy-queue` execution (`extend_on_heavy_queue`), `Lease.effective_activity_at` advances to `now` and `grace_deadline` resets to `None`. This prevents false expiry immediately after a long build finishes.
3. **Handling abandoned `Idle` / `Completed` workers:** If a `Busy` slot observes `OrcaWorkerStatus::Idle` or `Completed` with no active worktree process and no `heavy-queue` execution, and `grace_deadline` is unset, `grace_deadline` is set to `now + grace_period_sec` (if immediate reconciliation confirms completion, the task transitions to `Completed`). If still incomplete after `grace_deadline` (`now > grace_deadline`), the slot becomes `Faulted`. At exact equality (`now == grace_deadline`), the grace timer alone does not expire the lease, though the independent inactivity timer (`now - effective_activity_at > inactivity_timeout`) can still expire at that timestamp.
4. **Inactivity timeout:** When inactive elapsed time without external processes (`now - effective_activity_at`) exceeds `inactivity_timeout_sec + grace_period_sec`, the lease expires and the slot transitions to `Faulted`.

#### Unified Observation and Conflict Resolution for Webhooks and Periodic GraphQL Polling (`REQ-WS-010`)

Both webhooks and GraphQL polls normalize into the shared `GitHubObservation` type and feed the single idempotent transition function `apply_github_observation`.

```rust
pub enum ObservationSource {
    Webhook,
    GraphQlPoll,
}

pub struct GitHubObservation {
    pub source: ObservationSource,
    pub task_key: Option<TaskKey>,
    pub linked_issues: Vec<IssueNumber>,
    pub parent_issue: Option<IssueNumber>,
    pub base_priority: Option<PriorityTier>,
    pub blocked_by_issues: Vec<IssueNumber>,
    pub closed_issues: Vec<IssueNumber>,
    pub pr_number: Option<PrNumber>,
    pub fetch_started_at: TimestampSecs,
    pub github_updated_at: TimestampSecs,
    pub delivery_id_hash: Option<u64>,
    pub observed_state: ObservedGitHubState,
}
```

- **`worksteal-runtime` aggregation contract for multi-issue tasks:**
  - (a) For observations of issues or PRs belonging to an existing active task, `worksteal-runtime` resolves `task_key: Some(k)` via SQLite `task_issues` / `tasks.pr_number`. `task_key: None` is reserved for new task candidates and is rejected with `Err(DomainError::IssueAlreadyOwned)` if it collides with an existing active issue.
  - (b) During periodic GraphQL polling, `blocked_by_issues`, `base_priority`, and `closed_issues` are aggregated across all `linked_issues` of the task to build `GitHubObservation`. When a single-issue webhook arrives, the runtime never overwrites the whole `linked_issues` set with partial data; instead, it triggers immediate GraphQL reconciliation for that `task_key` and submits the full aggregated snapshot.
- **Ignoring stale GraphQL snapshots:** Any observation with `source == GraphQlPoll` and `fetch_started_at < task.last_webhook_observed_at` is harmlessly discarded as stale so polling never rolls back a newer webhook transition.
- **Same-second state ranking:** When `github_updated_at` ties within the same second, observations apply monotonically according to forward lifecycle rank (`Open < InMergeQueue < Ejected < Merged`), ignoring regressive events (ejection is represented explicitly as `Ejected`, and a same-timestamp, same-rank `Ejected` is discarded as a redelivery of an already-applied ejection). The comparison baseline is the higher rank of `last_observed_github_state` and the task's primary state, and direct API entry (`on_merge_queue_entered`) also advances the watermark. Lifecycle observations inapplicable to the current primary state (`Ejected` outside `InMergeQueue`, or `InMergeQueue` when already in the merge queue or merged) are discarded without modifying metadata or any watermarks.
- **Delayed redelivery after `webhook_dedup` TTL:** SQLite prunes `webhook_dedup` after `storage.webhook_dedup_ttl_sec` (default 86400 seconds), and any delayed redelivery arriving after pruning is still absorbed idempotently by `apply_github_observation` via `github_updated_at` and state-rank comparison.

#### Worktree Handover Three-Branch Decision and Safety Conditions (`REQ-WS-021` to `REQ-WS-023`)

1. **Comprehensive classification of unpushed local diffs:** In a worktree without a PR, uncommitted changes, unpushed commits, untracked files, work on a detached HEAD, existing `git stash` entries, and branches that have diverged from remote or lack an upstream are all classified as `WorktreeState::NoPrWithUnpushedLocalDiff` (silently discarding or losing them is prohibited).
2. **Necessary and sufficient conditions for `existing_worktree_handover_safe == true`:** Evaluates to `true` only when all four conditions hold; if any condition fails or cannot be inspected, it fails safe (`false` -> `Escalated`):
   - Termination of the prior worker and all child processes inside the worktree is confirmed.
   - `.git/index.lock` is absent.
   - No `rebase`, `merge`, `cherry-pick`, or `bisect` is in progress.
   - HEAD is not detached.
3. **Decision rules for all four variants:**
   - `HasExistingPr { pr_number }` -> Leave the original worktree untouched and check out the remote PR branch in a new child worktree.
   - `NoPrWithPushedBranch` -> Check out the remote working branch in a new child worktree and continue.
   - `NoPrWithUnpushedLocalDiff` -> Hand over the existing worktree only when policy is `HandoverOrEscalate` and `existing_worktree_handover_safe == true`; otherwise transition to `Escalated` while preserving diffs.
   - `NoPrClean` -> Create a new child worktree from the default base branch and start.

### 2.4 Core Decision and Transition Function Signatures

Transition functions targeted by Lean 4 proofs operate at single `&mut RepoPool` granularity, covering all operations as pure functions.

```rust
pub fn apply_github_observation(
    pool: &mut RepoPool,
    new_task_key: TaskKey,
    obs: GitHubObservation,
    retry_policy: &RetryPolicy,
    issue_close_verify_grace_sec: DurationSecs,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_entered(
    pool: &mut RepoPool,
    pr_number: PrNumber,
    obs_time: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_merged(
    pool: &mut RepoPool,
    pr_number: PrNumber,
    closed_issues: &[IssueNumber],
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_ejected(
    pool: &mut RepoPool,
    pr_number: PrNumber,
    reason: EjectionReason,
    retry_policy: &RetryPolicy,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn verify_merged_issue_closures(
    pool: &mut RepoPool,
    task_key: TaskKey,
    closed_issues: &[IssueNumber],
    issue_close_verify_grace_sec: DurationSecs,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn link_pr_to_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    pr_number: PrNumber,
) -> Result<TransitionOutcome, DomainError>;

pub fn evaluate_heartbeat(
    pool: &mut RepoPool,
    worker_key: WorkerKey,
    signal: CompositeHeartbeatSignal,
    hb_policy: &HeartbeatPolicy,
    retry_policy: &RetryPolicy,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn tick_cooldown(
    pool: &mut RepoPool,
    now: TimestampSecs,
) -> TransitionOutcome;

pub fn promote_stale_prs(
    pool: &mut RepoPool,
    stale_pr_threshold_sec: DurationSecs,
    now: TimestampSecs,
) -> TransitionOutcome;

pub fn schedule_and_steal(
    pool: &mut RepoPool,
    host_budget: &GlobalHostBudget,
    global_paused: bool,
    next_epoch: &mut FencingEpoch,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn verify_fencing(
    pool: &RepoPool,
    task_key: TaskKey,
    reported_epoch: FencingEpoch,
) -> Result<(), DomainError>;

pub fn verify_fencing_and_complete(
    pool: &mut RepoPool,
    task_key: TaskKey,
    reported_epoch: FencingEpoch,
    closed_issues: &[IssueNumber],
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn verify_fencing_and_update_status(
    pool: &mut RepoPool,
    task_key: TaskKey,
    reported_epoch: FencingEpoch,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn enqueue_task(
    pool: &mut RepoPool,
    new_task_key: TaskKey,
    linked_issues: Vec<IssueNumber>,
    parent_issue: Option<IssueNumber>,
    blocked_by_issues: Vec<IssueNumber>,
    priority: PriorityTier,
) -> Result<TransitionOutcome, DomainError>;

pub fn complete_awaiting_task_manually(
    pool: &mut RepoPool,
    task_key: TaskKey,
) -> Result<TransitionOutcome, DomainError>;

pub fn recover_escalated_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
) -> Result<TransitionOutcome, DomainError>;

/// Checks `TaskNotFound` then `InvalidStateTransition` (`Completed` / `Escalated`) before mutating state.
pub fn escalate_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    cause: ExternalEscalationCause,
) -> Result<TransitionOutcome, DomainError>;

/// Checks `TaskNotFound` then `InvalidStateTransition` (non-`Escalated`) before mutating state.
pub fn complete_escalated_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
) -> Result<TransitionOutcome, DomainError>;

/// Evaluates all 15 conditions of `WellFormed(pool, next_epoch)` (1:1 with the fields of Lean's `structure WellFormed`).
pub fn is_well_formed(pool: &RepoPool, next_epoch: FencingEpoch) -> bool;

pub fn exclude_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    by_label: bool,
) -> Result<TransitionOutcome, DomainError>;

pub fn unexclude_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    by_label: bool,
) -> Result<TransitionOutcome, DomainError>;

pub fn reprioritize_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    priority: PriorityTier,
) -> Result<TransitionOutcome, DomainError>;

impl SchedulerState {
    /// Checks `RepoKey` duplicates, cross-pool `WorkerKey` duplicates, active lease epochs,
    /// and `is_well_formed` in order, rejecting before mutating state.
    pub fn add_pool(&mut self, pool: RepoPool) -> Result<(), DomainError>;
    /// Checks unknown repository, cross-pool `WorkerKey` duplicates, and pool-local checks before registering.
    pub fn register_worker(&mut self, target_repo: RepoKey, target_worker: WorkerKey) -> Result<(), DomainError>;
    /// Checks unknown repository (`RepoNotFound`) then remaining busy workers (`RepoHasBusyWorkers`), then removes and returns the pool.
    pub fn remove_pool(&mut self, target_repo: RepoKey) -> Result<RepoPool, DomainError>;
    /// Updates the cross-repository host resource budget.
    pub const fn set_host_budget(&mut self, budget: GlobalHostBudget);
}

pub fn set_pool_paused(
    pool: &mut RepoPool,
    paused: bool,
) -> TransitionOutcome;

pub fn decide_worktree_handover(
    worktree_state: WorktreeState,
    policy: WorktreePolicy,
    existing_worktree_handover_safe: bool,
) -> WorktreeHandoverDecision;

pub fn check_action_authority(
    action: RequestedAction,
) -> AuthorityDecision;
```

- `verify_fencing` is shared across all three entrypoints (completion reports, status updates, and push verification) and always returns `Err(DomainError::StaleEpoch)` when `active_lease == None` or the `epoch` mismatches (`REQ-WS-019`).
- **`TaskKey` duplicate rejection (ULID scheme):** `enqueue_task` and `apply_github_observation` (when creating a new task with `obs.task_key == None`) accept a Shell-generated ULID `new_task_key: TaskKey` and reject with `Err(DomainError::DuplicateTaskKey)` without modifying `RepoPool` if that `TaskKey` already exists in `pool.tasks` (inductively preserving `WellFormed(pool, next_epoch)` condition 1 without a central sequence counter).
- **Issue exclusivity rejection:** During new task registration or sync via `enqueue_task` or `apply_github_observation`, if `linked_issues` shares even one `IssueNumber` with another active (`state != TaskState::Completed`) task, the function returns `Err(DomainError::IssueAlreadyOwned)` without modifying `RepoPool` (`REQ-WS-034`).
- **PR uniqueness rejection:** During PR linking via `link_pr_to_task` or `apply_github_observation`, if the specified `PrNumber` already belongs to another active (`state != TaskState::Completed`) task, the function returns `Err(DomainError::PrAlreadyLinked)` without modifying `RepoPool` (`REQ-WS-034`).
- **Initial dependency lookup for `enqueue_task` and `pr_merged_at` clock source:** Before calling `enqueue_task`, `worksteal-runtime` fetches initial `blocked_by_issues` for `linked_issues` from GitHub (failing safe by rejecting enqueue or holding the task in `Blocked` until initial sync succeeds if unavailable). `pr_merged_at` records local `Clock` observation time `now`, and grace expiry checks `now >= pr_merged_at.saturating_add(issue_close_verify_grace_sec)`.
- **Aeneas-compatible set helpers:** `normalize_issue_list` (insertion sort plus adjacent deduplication), `has_common_issue` (two-pointer scan), `filter_internal_blockers`, and `all_issues_closed` use explicit index `while` loops over immutable slices, completing all `DuplicateTaskKey`, `IssueAlreadyOwned`, and `PrAlreadyLinked` checks in a read-only phase before `pool.tasks.push(...)`.
- `set_pool_paused` and `SchedulerState::set_global_paused` apply immediate `pause`/`resume` to pure state (`REQ-WS-003`). `SchedulerState::set_host_budget` updates observed host resource budget values (`REQ-WS-007`).
- **`escalate_task` accepted states:** Accepts every state except `Completed` and `Escalated` (matching the guard of Quint's `requestRestrictedAction`). If an active lease exists, it releases the lease, returns the slot to `Idle`, and emits `InterruptWorker` for the prior worker (enforcing `REQ-WS-025` "never execute"). It always emits `NotifyLieutenant` (`REQ-WS-026`).
- **`SchedulerState::remove_pool`:** Rejects removal of a repository with remaining `Busy` (including active `Draining`) workers with `Err(DomainError::RepoHasBusyWorkers)` (config-schema Section 3.2). By `WellFormed`, having no active slots guarantees no `Assigned` tasks remain.
- **Cross-pool uniqueness of `WorkerKey`:** `SchedulerState::add_pool` rejects a pool containing any worker already registered in another pool with `Err(DomainError::DuplicateWorkerKey)` (check order: `DuplicateRepoKey` -> `DuplicateWorkerKey` -> `StaleEpoch` -> `PoolNotWellFormed`). If the pool fails `is_well_formed`, it returns `Err(DomainError::PoolNotWellFormed)`. Hydration from persistence goes exclusively through constructing `SchedulerState::new` with the persisted `next_epoch` and calling `add_pool` per pool. `SchedulerState::register_worker` rejects an unknown `RepoKey` with `Err(DomainError::RepoNotFound)` and any cross-pool duplicate `WorkerKey` with `Err(DomainError::DuplicateWorkerKey)` before delegating to `RepoPool::register_worker` (which checks capacity and intra-pool duplicates). The Shell registers workers into `SchedulerState`-managed pools exclusively through this method and never calls `RepoPool::register_worker` directly (Theorem 2 no cross-repo assignment, `REQ-WS-005` and `REQ-WS-006`). Because the Quint specification fixes each worker's repository via `workerRepo`, cross-pool duplication cannot occur by construction, so no corresponding Quint action is needed for `SchedulerState::register_worker`.

---

## 3. Formal Verification and Lean 4 Theorem Proving Design

### 3.1 Inductive Invariant `WellFormed` and the 7 Lean 4 Target Theorems

For the Lean 4 functions extracted from `worksteal-domain` via Charon / Aeneas, we first define the structural invariant `WellFormed(pool, next_epoch)` and establish as the inductive base that it holds in the initial state and is preserved by every transition function (`REQ-WS-027`). Because `next_epoch` lives on `SchedulerState`, the predicate takes two arguments, `RepoPool` and `next_epoch` (Lean definition: `verification/lean-aeneas/WorkstealDomainProofs/Invariant/WellFormed.lean`).

#### Conditions Comprising `WellFormed(pool, next_epoch)`

1. All `TaskKey` values in `pool.tasks` are distinct (preserved inductively without a central sequence counter because `enqueue_task` and `apply_github_observation` reject `DuplicateTaskKey` in their initial read-only phase), and all `WorkerKey` values in `pool.slots` are distinct.
2. `pool.slots.len() <= pool.max_workers`.
3. For every task `t`, `t.state == TaskState::Assigned` if and only if `t.active_lease.is_some()`.
4. `Task.active_lease` and `WorkerSlot.current_task` form a bijection: a task `t` holds `active_lease = Some(l)` if and only if the slot for `l.worker_key` is active (`Busy` or paused `Draining`) and `current_task == Some(t.key)`. Every active slot holds an assigned task.
5. All active `Lease.epoch` values are pairwise distinct and strictly less than `next_epoch`.
6. For every task `t`, `t.linked_issues` and `t.blocked_by_issues` are deduplicated and strictly ascending, and `t.blocked_by_issues` is disjoint from `t.linked_issues` (no self-dependencies contained within the same task). When an observation replaces `linked_issues`, any absorbed dependencies are removed from `blocked_by_issues` regardless of primary state.
   - Additional condition: every `Assigned` task has an empty `blocked_by_issues` (so `blocked_task_never_assigned` can be read directly as a state property).
7. **Issue disjointness:** For any two distinct active (`state != TaskState::Completed`) tasks `t1 != t2`, `t1.linked_issues` and `t2.linked_issues` are disjoint (share no `IssueNumber`).
8. **PR uniqueness:** For any two distinct active (`state != TaskState::Completed`) tasks `t1 != t2`, there is no `p` such that `t1.pr_number == Some(p)` and `t2.pr_number == Some(p)` (at most one active task per PR).

#### Target 7 Theorems

| Theorem Name | Mathematical Statement (assuming `WellFormed(pool, next_epoch)`) | Requirements |
| --- | --- | --- |
| `no_double_assignment` | In every reachable state, at most one `Busy` worker holds any given `TaskKey` as `current_task` or under an active `Lease` (zero double assignment). | `REQ-WS-014` |
| `repo_worker_cap_preserved` | In every `RepoPool`, the number of `Busy` workers never exceeds `pool.max_workers`, and no worker from another repository is assigned across repositories (preserved across `reload` because `new_max_workers < current_busy_count` is rejected). No cross-repository assignment holds because single-`RepoPool` transitions only assign to slots in their own pool and the `SchedulerState` layer enforces cross-pool `WorkerKey` uniqueness (`DuplicateWorkerKey` rejection in `add_pool` and `SchedulerState::register_worker`; Lean name `no_cross_repo_assignment_reachable`). | `REQ-WS-005`, `REQ-WS-006` |
| `stale_epoch_rejected` | Any completion report, status update, or push verification (`verify_fencing*`) where `task.active_lease != Some(l) || l.epoch != reported_epoch` unconditionally returns `Err(DomainError::StaleEpoch)` and leaves `RepoPool` unchanged. | `REQ-WS-018`, `REQ-WS-019` |
| `blocked_task_never_assigned` | As long as `task.blocked_by_issues` contains at least one unresolved external `blocked by` issue (not `CLOSED` on GitHub and outside `task.linked_issues`), the task never transitions to `Assigned`. | `REQ-WS-008`, `REQ-WS-035` |
| `poison_pill_escalated` | After any failure transition reaching `task.retry.attempts.saturating_add(1) >= retry_policy.limit`, the task state is `TaskState::Escalated` and a `NotifyLieutenant` effect is emitted. | `REQ-WS-024` |
| `issue_disjointness_preserved` | In every reachable state, any two distinct active (`state != TaskState::Completed`) tasks `t1 != t2` share no `IssueNumber` between `t1.linked_issues` and `t2.linked_issues`, and any conflicting registration, `enqueue_task`, or sync returns `Err(DomainError::IssueAlreadyOwned)` without modifying state. | `REQ-WS-034` |
| `pr_uniqueness_preserved` | In every reachable state, no two distinct active (`state != TaskState::Completed`) tasks `t1 != t2` hold the same `PrNumber`, and any conflicting PR link or sync returns `Err(DomainError::PrAlreadyLinked)` without modifying state. | `REQ-WS-034` |

#### Proof Statement Shapes and Division of Work (Stage 2c-2: #21 / Stage 2c-3: #22 / Stage 2 Supplement: #26)

- **Different correctness strength for preservation vs. rejection:** Preservation of `WellFormed` across transitions is proved as partial correctness ("if the transition returns `ok`"), because transitions call `Vec.push` on `global_queue`, `local_deque`, and `tasks`, whose length upper bounds are outside `WellFormed`. Rejection theorems (`stale_epoch_rejected`, `IssueAlreadyOwned`, and `PrAlreadyLinked`) are proved as total correctness ("unconditionally returns `Err` and leaves the pool unchanged"), because rejection is decided before any `push` to the pool and intermediate `Task::new` / normalization steps cannot fail.
- **Three ignored branches for observations on existing tasks:** In `apply_github_observation`, if an observation targeting an existing task is stale (`is_stale_observation`), targets a `Completed` task, or carries an inapplicable lifecycle state (`is_lifecycle_inapplicable`, including `InMergeQueue` or `Merged` on `Escalated`), the function returns `Ok(ObservationIgnored)` rather than `Err` and leaves the pool unchanged. Rejection theorems for observations on existing tasks include this ignored outcome (Lean name `IgnoredOutcome`) in their conclusion.
- **Check priority during observation:** In both new-task and existing-task observations, issue-conflict checking runs before PR-conflict checking. The PR-conflict rejection theorem concludes a disjunction of `Err(IssueAlreadyOwned)` or `Err(PrAlreadyLinked)`; assuming no issue conflict, new-task creation unconditionally returns `Err(PrAlreadyLinked)`, and existing-task observation returns `Err(PrAlreadyLinked)` or `Ok(ObservationIgnored)` when stale, `Completed`, or inapplicable (`pr_uniqueness_rejects_observation_new_exact` / `_existing_exact`). `link_pr_to_task` always rejects with `Err(PrAlreadyLinked)`.
- **Split between #21 and #22:** #21 proved `WellFormed` preservation for 24 of the 27 public transitions excluding the 3 composite transitions (`wellFormed_basicStep`), Theorem 6 preservation across those 24 transitions plus rejection (enqueue and observation), Theorem 4 transition form and assignment path, and Theorem 7 preservation, acceptance, and rejection (link and observation). #22 proved preservation for the 3 composite transitions (`apply_github_observation`, `schedule_and_steal`, `evaluate_heartbeat`), the "every reachable state" statements via `Step` and `Reachable` across all 27 public transitions (`reachable_wellFormed` and `*_reachable` for Theorems 1, 2(i), 4, 6, 7), Theorem 2(ii) no cross-repo assignment at the `SchedulerState` layer, and Theorem 5 heartbeat paths and public entrypoints.
- **#26 (Stage 2 supplement):** Added `escalate_task` and `complete_escalated_task` to the public transitions (29 public transitions = 26 basic + 3 composite), proved that GitHub observations never move `Escalated` (`escalated_preserved_by_observation`), and proved `SchedulerState::set_host_budget`, `remove_pool`, and `add_pool`'s `is_well_formed` gate (`is_well_formed_sound`, `add_pool_rejects_ill_formed`). For `escalate_task`, both rejections and acceptance (`restricted_action_escalated`: `Escalated`, no lease, `next_retry_at = None`, `attempts` unchanged, active slot returned to `Idle`, `NotifyLieutenant` emitted) were proved with total correctness; for `complete_escalated_task`, both rejections and acceptance (`complete_escalated_task_accepts`) were proved with total correctness. `apply_github_observation` preserves `Escalated` and no-lease after any observation (`escalated_preserved_by_observation`, partial correctness, while still syncing metadata and blockers), and both direct entrypoints were proved to return `Ok(ObservationIgnored)` with unchanged pool under total correctness (`escalated_ignores_merge_queue_entered`, `escalated_ignores_merge_queue_merged`). `is_well_formed` is proved sound in Lean, with completeness backed by Rust tests.
- **Reachability assumptions:** `Reachable` covers states reachable from `RepoPool::new` using only successful steps of the 29 public transitions, assuming the Shell never directly mutates `RepoPool` fields (which are `pub` in Rust) outside those 29 transitions (enforced by Stage 3 boundary checks). Because `next_epoch` is shared across pools, `bump` steps from allocations in other pools are included in `Reachable`, and `wellFormed_mono_epoch` proves `WellFormed` is preserved as `next_epoch` increases. `SchedReachable` at the `SchedulerState` layer comprises `add_pool`, `set_global_paused`, `set_host_budget`, `register_worker`, `remove_pool`, and lifted single-pool transitions. Because `add_pool` checks incoming pools with `is_well_formed` and `is_well_formed_sound` implies `WellFormed`, hydration (`SchedulerState::new` with persisted `next_epoch`, then `add_pool` per pool) enters `SchedReachable` directly without modifying the base of single-pool `Reachable`. The lifted transitions (`PoolStep`) are the 28 transitions obtained by excluding only `RepoPool::register_worker` by function identity from the 29 public transitions; `poolStep_noNewWorkers` and `poolStep_keys` mechanically prove that these 28 transitions introduce no new `WorkerKey` and do not change `repo_key`. `SchedulerWellFormed` consists of `WellFormed` for each pool, cross-pool `WorkerKey` disjointness, and `RepoKey` uniqueness.
- **Shape of Theorem 5:** Merge Queue ejection failure (`apply_ejection_to_task` and public entrypoint `on_merge_queue_ejected`) is proved with total correctness. Because the heartbeat failure helper `fault_worker_and_release` moves `local_deque` entries into `global_queue` via `push` before checking the retry limit, total correctness is proved under the capacity assumption that the sum of `global_queue` and the slot's `local_deque` lengths is below `Usize.max`, and without that assumption as partial correctness ("if `ok`"). Public entrypoints `evaluate_heartbeat` (when the assigned task's lease expires) and `apply_github_observation` (when an existing `InMergeQueue` task receives `Ejected` and leaves `InMergeQueue`) are likewise proved with partial correctness: whenever the limit is reached, the task becomes `Escalated` and emits `NotifyLieutenant`.

### 3.2 CI Zero Gates (Lean 4 / Aeneas)

CI enforces all five metrics below to be strictly **0** across both `worksteal-domain` and `tools/syn-check/judge` (`verification/lean-aeneas/scripts/verify.sh`, CI job `Lean Verify Gate`):

1. **Extraction artifact drift = 0:** Zero diff between committed Lean files and fresh Charon -> Aeneas re-extraction of `worksteal-domain` and `tools/syn-check/judge`.
2. **`lake build` warnings = 0:** All libraries treat build warnings as errors and pass with zero warnings.
3. **Transitive uninterpreted axiom references = 0:** After confirming every file under the proofs directory is imported into the audit target, transitive dependency traversal from all definitions in the extracted models outside `.Insts.` (with a per-module minimum root count) reaches nothing outside the three standard axioms, including Aeneas-generated `axiom` stubs (`Option::eq`, `Option::clone`, `Debug`, and similar) (`AxiomAudit.lean`).
4. **`sorry` = 0:** Zero occurrences of `sorry`, `admit`, or trust-escaping syntax (`native_decide`, `axiom` / `opaque` declarations including qualified forms, `set_option linter.* false`, and similar) in handwritten proof files.
5. **Axiom audit = standard 3 axioms only:** Every constant defined in proof modules (including `private` constants, with no name exclusions) depends only on a subset of `{propext, Classical.choice, Quot.sound}`, every required theorem exists, and `Lean.collectAxioms` (the same traversal as `#print axioms`) produces the same result across whole modules rather than relying on a handwritten `#print axioms` list.

### 3.3 Clean-Room Quint Isolation and Veil / Aeneas Environment Separation

- **Clean-room specification isolation:** `verification/quint/*.qnt` authored in Stage 1 is derived solely from [docs/spec/srs.md](../spec/srs.md) and `features/*.feature`, never reverse-engineered from Rust code (`REQ-WS-028`).
- **Complete toolchain separation:** Because specification-side Lean (Veil -> Lean) and implementation-side Lean (Charon / Aeneas -> Lean) require different Lean versions, their directories, `lean-toolchain` files, `lakefile` definitions, and CI jobs are kept completely separate:

```text
verification/
  quint/                 # Quint specs (.qnt), mutants, Gherkin-mapped quint tests
  lean-veil/             # Specification-side Lean (dedicated Veil lean-toolchain and lakefile)
  lean-aeneas/           # Implementation-side Lean (dedicated Aeneas lean-toolchain, lakefile, 7 theorem proofs)
```

---

## 4. Imperative Shell (`worksteal-runtime` / `worksteal-cli` / `worksteal-lint`) Design

### 4.1 Single Event Loop, Port Traits, and External Boundary Adapters

Following the single-writer principle, `worksteal-runtime` funnels all inputs (local webhooks, periodic GraphQL polling, heartbeat timers, CLI commands, and `SIGHUP` config reloads) through one bounded channel into a single event loop.

To execute ITF 1:1 MBT replays deterministically, all external boundaries are abstracted as port traits in `worksteal-runtime` (`src/ports/`). Production injects real adapters (`src/adapters/`), while tests and MBT inject deterministic mocks (`src/fakes/`). All six ports share the same error type `PortError` (`Unavailable` and `RateLimited` are retryable; `Malformed` and `Rejected` are non-retryable).

| Port Trait | Production Adapter | Responsibilities and Boundary Guards |
| --- | --- | --- |
| `ClockPort` | `SystemClock` | Supplies current UNIX seconds (`TimestampSecs`). The core holds no clock and receives driver-read timestamps as input values (backward jumps are clamped to the maximum timestamp the core has received, persisting even if the driver is recreated on the same core). MBT injects a manually stepped `FakeClock`. |
| `GitHubPort` | `GitHubGraphQlAdapter` | Fetches per-repository snapshots (`RepoSnapshot`) and single-task immediate reconciliation snapshots (`TaskSnapshot`). Parses raw JSON into typed DTOs at the boundary (PBT target), while pure functions in the core (`runtime_core/observation_mapping.rs`) map DTOs to `GitHubObservation` (PRs first look up an owning task by PR number or closing issues; if owned, the observation covers the task's linked issues union the closing issues, otherwise the closing issues alone; closed issues and blockers are gathered from issue snapshots in that set, keeping the task's current blockers if an issue is missing from the snapshot; existing task issues collapse into one observation per task without attaching the PR number or advancing ordering timestamps when the task already has a PR; unowned open issues map 1 issue = 1 task; issues with excluded labels do not create new tasks, and existing tasks synchronize `excluded_by_label` to the snapshot). |
| (Ingress only) | `LocalWebhookServer` | Binds exclusively to `127.0.0.1`, receives forwarded events from Orca's GitHub event bridge, verifies shared-secret HMAC and rejects oversized bodies immediately, then sends `WebhookDelivery { delivery_id_hash, received_at, event }`. `WebhookEvent` has three variants: `MergeQueue` (applies Merge Queue transitions directly), `Reconcile` (partial data triggering a fresh task snapshot), and `Ignored` (records deduplication only) (N1). |
| `OrcaPort` | `OrcaCliAdapter` | Handles `claude-start-gate` pre-launch checks (`check_start_gate`) and launch recording (`record_start`), worker launches (initial unsent launches dispatch directly under PR #71 `start_authorized`; after transmission starts or on prior-Run reconciliation, `task-list` and `worker-list --full` return `Found` only when the marker uniquely identifies a worker, otherwise `Unconfirmed`, holding without auto-relaunch and sending one cause-specific notice), status queries (out-of-vocabulary states map to `OrcaStatusSample::Unknown`), and worker stops (on `stop_unknown`, never auto-resends `worker-stop` and never falls back to `worker-abandon`; monitors via `worker-show` and notifies the responsible Orca Bot once). Explicit single-entry operator confirmation of non-launch uses `worksteal confirm-not-started` (zero side effects under `--dry-run`, audit-logged, idempotent). Invokes binaries directly via `Command::new` without a shell and enforces strict timeouts. |
| `GitWorktreePort` | `GitWorktreeAdapter` | Performs D3 worktree inspection (`inspect_worktree`; `unpushed_safe` reflects only the adapter-observable safety conditions, while the core combines prior-worker exit status per N13; for `NoPrWithPushedBranch`, returns the actual pushed remote branch name in `pushed_branch` so the core creates a child worktree on that branch, or escalates if missing), idempotent child worktree creation (`prepare_child_worktree`), and `pre-push` guard installation (`install_push_guard` to block stale-`epoch` pushes). Prohibits `git push --force` and fails safe (`Escalated`) when inspection fails. |
| `HostBudgetPort` | `HostBudgetMonitor` | Reads macOS `sysctl kern.num_files`, `heavy-queue status`, active Lean / Apalache process counts, and worktree process / `heavy-queue` activity markers for composite heartbeats. Read-only; fails safe on read errors by returning a saturated budget that halts new assignments. |
| `LieutenantNotifierPort` | `LieutenantNotifier` | Sends notifications (`Escalated`, `Handover`, `ReloadFailed`, `DeliveryAbandoned`, `SnapshotUnavailable`) to the responsible Orca Bot (`escalation.target_bot`). Includes an idempotency key in the body so recipients can deduplicate. Handover notices are held until launch success for the same repo, task, and epoch is persisted, resulting in 0 sends if never launched and 1 send on normal completion (a crash after send and before persistence resends with the same key on restart). For `UnpushedDiffUnsafe` escalations, the core takes the original worktree path explicitly from the caller (prior owner's `DispatchRecord.worktree` before assignment, or the launch command's `Existing` path on pre-launch re-inspection rejection, never looking up `dispatches` at render time because a new owner's reservation row may overwrite it). The path is persisted in `payload_json` as `WorktreeDisclosure` together with creation-time `escalation.target_bot` and `escalation.channel`, and written only in the `orca-mail` body as a single line `worktree_path: <JSON string>` (escaping newlines and spaces via JSON, and encoding non-UTF-8 paths via `WorktreePath::to_stored` `bytes:` format, or `worktree_path: null` if unknown). It is never written to `stdout` channels, subjects, arguments, logs, metrics, or `DeliveryAbandoned`. Before every initial send and retry, the core verifies that the stored `target_bot` is addressable and that the repository's current `target_bot` and `channel` match the stored values; if mismatched, missing, or invalid, the row stays `pending` or `failed_retry` without consuming retry attempts (delivering once if config is restored; invalid names are never auto-corrected). Disclosure-bearing notices are never abandoned regardless of failure type (`fail_delivery`): failures where `RetrySchedule::after_failure` returns `DeadLetter`, namely `Rejected` (Orca `ok:false`), `Malformed` (responses missing `ok` such as `bot_not_found`), and transient errors reaching the limit (10 attempts), roll back the attempt increment and retry the same row after `RetrySchedule::MAX_BACKOFF_SECS` (300 seconds) with `last_error_code = DisclosureHeld`. Transient errors below the limit (`Unavailable` and similar) consume attempts with normal backoff. Non-disclosure notices keep standard limits and abandonment. Held rows remain `failed_retry` with no dedicated log or metric (rows paused on destination/channel mismatch also keep `last_error_code` unchanged). Rows with invalid names or rejected by the target Orca Bot remain held until fixed by an operator. The adapter sends only through the stored channel and fails without falling back to `orca-mail` if the channel differs. Addressable bot name rules (1 to 64 characters, not starting with `-`, no whitespace or control characters) live in one place, `EscalationSettings::is_addressable_bot`, shared by config validation and delivery. Never includes secrets or tokens. |
| (Expose only) | `PrometheusMetricsServer` | Serves `GET /metrics` on the configured `metrics.bind_addr` (default `127.0.0.1`; any valid IP address including explicit LAN/VPN IP or `0.0.0.0` is supported). Read-only and free of secrets. |

#### Sans-I/O Core `RuntimeCore<S: CommitSink>`

- The core (`src/runtime_core.rs`) holds zero ports and exposes only `handle(&mut self, RuntimeEnvelope { now, input }) -> RuntimeOutputs { requests, replies, fatal }`. External calls are emitted as `PortRequest` (`Deliver`, `RecordStart`, `CheckStartGate`, `InspectWorktree`, `FetchTaskSnapshot`, `ReadConfig`) for the driver to execute and feed back as inputs. All domain transitions pass through `CoreGateway` (`WS-LINT-010`).
- Inputs are grouped by sender: `Timer` (`CooldownSweep`, `StalePrSweep`, `IssueCloseSweep`, `ScheduleRound`, `OutboxDue`), `Observation` (`RepoSnapshotFetched`, `TaskSnapshotFetched`, `WebhookReceived`, `FetchFailed`), `Heartbeat` (`WorkerSampled`, `HostSampled`), `Gate` (`StartGateChecked`, `WorktreeInspected`), `Delivery`, `Control` (`TaskControl`, `PoolControl`, `ReportControl`), `Config` (`ReloadRequested`, `ConfigRead`, `ConfigReadFailed`), and `Restarted`. Handlers are split across `*_step.rs` `impl` modules.
- Each step executes in order: `CoreGateway::prepare` (or `prepare_batch`) -> render effects into Outbox rows with delivery payloads -> `CommitSink::persist` (one transaction committing domain deltas and the Shell row bundle `CommitBatch`) -> `CoreGateway::commit`. Rejections persist only an audit row via `CommitSink::persist_side` in a small transaction and return the rejection reply. Only persistence failure returns `fatal`, prompting the driver to discard the core and hydrate from the DB. If `SyncDriver` hits its per-`drive` input cap (default `MAX_STEPS`) with inputs still pending, it returns `FatalError::StepLimitExceeded` without discarding state.
- **Two-phase external checks:** For pools where `orca.start_gate_command` is set and `allowed_agents` includes `claude`, `ScheduleRound` emits `CheckStartGate { repo, seq }` before issuing an epoch, and performs a single assignment (`ScheduleOne`) within the same input only when `StartGateChecked { repo, seq, verdict }` permits it (verdicts older than `tick_interval_sec` or with a mismatched `seq` are discarded; stale queries and queries for pools no longer gated or removed from config are cleared across all pools at round start and after reload commit; paused pools are never queried). Because `claude-start-gate` spacing is global, no new query is issued while any pool has a query in flight or an unfinished launch requiring `record_start` (`Pending`, `InFlight`, `FailedRetry`), serializing gated launches across all gated pools until launch recording completes (REV37-001). Non-gated pools iterate `Idle` slots in `schedule_and_steal` order for single assignments. When a gated handover requires a pre-assignment re-inspection, the prior gate permit is consumed; after re-inspection, a fresh permit is acquired through the same global gate and verified against re-inspection freshness, target task, prior owner, and target slot before commit. If no query slot is available or the permit expires, the next round re-evaluates candidates and worktree state. Reassignment of a task with a prior owner (an earlier epoch row in `worker_dispatches`) waits for `InspectWorktree` and applies `decide_worktree_handover` with `existing_worktree_handover_safe = inspection.unpushed_safe && latest Orca sample of prior worker at prior owner's epoch is terminal (Completed or Errored)` (samples are paired with their epoch: the worker's active lease epoch if leased, otherwise the last dispatched epoch for that worker; mismatched epoch, `Unknown`, or missing sample evaluates to `false`, per REV37-006). Initial inspection and pre-assignment re-inspection each carry a unique sequence number matched alongside repo, task, and worktree on reply, applying only to the prior owner recorded at request time. The synchronous driver reads the clock after external work completes so the core checks inspection and gate freshness against that timestamp. Inspection requests carry request time and successful results carry `inspected_at`, expiring after `2 * tick_interval_sec` to trigger re-inspection (REV37-007, allowing a result from the previous round to be consumed even if round spacing slightly exceeds `tick_interval_sec`, per RR37-001). An inspection failure for the current request escalates a `Queued` task with the same prior owner even while the pool is paused. Every inspection request writes a `WorktreeInspectionRequested` audit row. `EscalatePreservingDiff`, inspection failure, or unknown prior worktree invokes `escalate_task(UnpushedDiffUnsafe)` without advancing epoch (D3, N13). In the same transaction as assignment commit, the core enqueues `Interrupt` for the old epoch and a `Handover` notice to the responsible Orca Bot (Q13).
- **Observations:** `MergeQueue` webhooks apply via `apply_github_observation` (`source = Webhook`, retaining the task's linked issues and blockers) to the task owning that PR. Ordering uses payload `at` (`github_updated_at`), while the reception barrier `last_webhook_observed_at` and cooldown/grace start use loop `now`. If no task owns the PR, the event is rejected and audited as `TaskNotFound`. Webhooks for unconfigured repositories (`MergeQueue` or `Reconcile`) never call GitHub; they write deduplication and a `WebhookUnknownRepo` audit row in one small transaction and discard (REV30-008). `FetchFailed { repo, task, error }` carries the target task for single-task refetches. After three consecutive `Malformed` refetches on the same task (counter resets on `TaskSnapshotFetched`), a pre-merge task with a linked PR issues one PR-only fallback `TaskSnapshotRequest { issues: [], pr: Some(..) }` to check merge status; all other tasks (including `AwaitingIssueClose`) and tasks whose fallback also fails send one `SnapshotUnavailable` notice to the responsible Orca Bot (key `snapshot-unavailable:{repo_id}:{task_ulid}`) and stop being retried by `IssueCloseSweep` (manual completion per Q16, REV30-002). The counter lives only in memory; even if reset on restart, the idempotency key deduplicates the notice to one message.
- **Control inputs:** Reported epochs arrive as raw `u64`; `0`, stale epochs, or unknown tasks are rejected, audited, and counted as `StaleEpoch` (epochs exceeding `i64::MAX` leave the audit `epoch` column null and record the value as text in `summary`). `CompleteTask` invokes `complete_awaiting_task_manually` for `AwaitingIssueClose` (Q16) and `complete_escalated_task` for `Escalated`. `RequestRestricted` invokes `escalate_task(RestrictedAction)` when `check_action_authority` flags a restricted action. `OrcaStatusSample::Unknown` never calls `evaluate_heartbeat`. If `PoolControl::ScheduleWorker` fails preparation, it returns `Rejected` (REV37-010).
- **Outbox delivery state machine (`src/outbox/`):** `Pending` -> `InFlight { attempt }` -> `Delivered`; retryable failures move to `FailedRetry { attempt, next_at }` (`min(5 * 2^(attempt - 1), 300)` seconds, at least 60 seconds for `RateLimited`); the 10th failure or any non-retryable failure moves to `DeadLetter` (enqueuing one `DeliveryAbandoned` notice for non-`Notice` rows; dead `Notice` rows do not cascade). Launches confirmed as not started pass through Section 4.5 authorization and mark superseded assignments `Superseded`. Rows with possible transmission start proceed to reconciliation after restart, retaining reconciliation and recording obligations beyond attempt limits or terminal states. Stops and notices redeliver the same command after mid-delivery crashes, with destinations handled per Section 4.6.
- If delivery-time re-inspection of an existing worktree rejects handover, both launch and handover notice are cancelled. Even after a mid-delivery crash, if a complete listing of the original Run confirms the launch marker is absent and Git re-inspection rejects handover, an empty reservation row is kept in history to exclude it as the next handover source. While the marker cannot be reconciled, reconciliation retries; if a dispatch is found, that launch is recorded. When an operator recovers the task, normal assignment re-inspects the old worktree and chooses existing-worktree continuation, new child worktree, or re-escalation based on current diffs and prior-owner exit state.
  - Multiple newly due launches transition to `InFlight` and deliver one at a time in commit order, re-evaluating remaining delivery conditions after persisting the previous result. When a launch reply is lost, all pools pause new launches; even after reconciliation locates the dispatch, subsequent launches keep their original state and attempt counts until gate recording completes. Only when a normal `worker-start` reply's dispatch and `GateRecordPendingDirect` are persisted in the same transaction are non-gated deliveries for other tasks permitted. Dispatches found via reconciliation persist with `GateRecordPendingLocated` and hold all pools just like unknown-origin rows. Interrupts and notices continue delivering.
  - If a stop interrupts pre-launch reconciliation, the reserved delivery attempt is rolled back. If launch transmission started but its result cannot be determined, its worktree and `OrcaStartUnconfirmed` persist in SQLite; after restart, the marker is read to settle the dispatch and any required gate recording before any new launch. Reconciliation failures or empty listings retain the same delivery row regardless of attempt limit and schedule re-reconciliation without incrementing launch count. If a prior owner is located concurrently with a pre-launch stop, the dispatch and worktree are persisted and the unused attempt reservation is rolled back once alongside gate-recording outcome.
  - Gate recordings whose prior owner was confirmed exited during Run acknowledgement persist `OrcaRunExited` on that delivery row (or `OrcaRunExitedDirect` when direct-reply evidence exists). Until recording completes, this reconciliation result carries over across subsequent Run acknowledgements.
- Stop commands targeting a prior owner with no recorded dispatch reconcile the launch key against the original Run. On Run switch, unresolved stop commands and launch history entries lacking a dispatch persist the reconciliation Run and continue using it across later switches. If stop or exit of the reconciled dispatch cannot be confirmed, its ID and retry are persisted and audited; if the repository has a configured notification target, one `StopUnconfirmed` notice is enqueued in the same commit, and restarts continue stopping the same dispatch.
- **`Launch` delivery (`SyncDriver`, REV36-011):** For `WorktreeAssignment::NewChild`, executes `prepare_child_worktree` -> `install_push_guard` -> `start_worker` (using the created worktree as existing) -> `record_start` (if gated) as one delivery. Failure at any step fails the whole delivery (each step is idempotent). If `record_start` alone fails after launch succeeds, it returns `LaunchedUnrecorded { receipt, worktree, error }`; the core persists the dispatch and worktree in `worker_dispatches` (so later interrupts reach it), writes a `GateRecordStartFailed` audit row, and marks the row failed for retry. On retry, an entry with a recorded dispatch for that epoch is never relaunched; even if the lease is gone, it emits only `RecordStart { key, repo }` (without querying the start gate while the row remains unfinished, REV37-008).
- **`--dry-run` (SC-026):** `build_dry_run(HydrationInput, ShellRecords, ValidatedConfig) -> RuntimeCore<DryRunSink>` takes no ports. Input comes solely from `ReadOnlySnapshot::load` (reads domain and Shell rows in one read transaction opened with `SQLITE_OPEN_READ_ONLY` and immediately closed; writes zero bytes to the DB file and `-wal`, while `-shm` is managed by SQLite as a read index and outside the zero-byte guarantee). With `DryRunSink::EMITS_REQUESTS = false`, the core emits zero port requests for any input (all requests pass through `RuntimeCore::request` and are dropped there, RR37-002). Request-emitting assignment paths (`dispatch_due`, gated rounds, D3 inspection requests) branch without registering pending query/inspection state. Gated pools plan one assignment assuming approval, and tasks with a prior owner emit a planned inspection (`WorktreeInspectionRequested` audit row) followed by the planned steal, since a planning core cannot run the inspection. Steps and Shell rows (Outbox and audit rows) that would have committed are collected as `PlannedOperation`, using `PersistedStep::planned` strictly for `DryRunSink` to advance in-memory state for observations only. Assignment decisions (`assign_one` and everything downstream of it: assignment, stealing, handover, and the escalation that accompanies a handover) are written to the plan without being adopted (`Assignment::Planned`), so a planning core never holds an `Assigned` task, a lease, or an issued `epoch` that does not exist in production, and a round plans at most the first assignment of each repository; `commit_step` refuses as an inconsistency any other step of a planning core that would advance `next_epoch`. The daemon loop drains the plan after every input and writes it as `planned_operation` log lines. When the DB file does not exist, `StartupSequence::open_planning` builds the core from `HydrationInput::empty()` (the same state a freshly created DB loads) without creating any file (SC-047).
- **Effect stages and port sets (`daemon.effects`, REQ-WS-038):** the effect stage (`DaemonEffects::{Production, Observe, DryRun}`, the stricter of the CLI flag and the configuration) selects one composition root. `Production` assembles `ProductionPorts` (five ports). `Observe` assembles `ObserveAdapters`, which owns only `GitHubGraphQlAdapter`, `HostBudgetMonitor`, and `OrcaStatusReader` (builds `worker-show --dispatch --full --json` only, without `--from`); it cannot produce a `PortBundle`, so no Orca write, Git worktree operation, or notification is reachable from observe mode by type. `DryRun` has no ports. The loop takes reads through `ObservationPorts { github, host, orca: &mut dyn OrcaStatusPort }`, which production projects from its `PortBundle` (`OrcaPort: OrcaStatusPort`); delivering requests needs a `PortBundle`, so the observe loop has no delivery path and stops on an inconsistency if a planning core ever emits a request. Separating observation (read) ports from effect (write) ports is a DDD responsibility boundary of the Imperative Shell; it does not change the Functional Core or its Lean proofs.
- **Configuration:** Both startup and reload use `read_config_bounded` (pre-rejecting by metadata length and using `take(MAX_INPUT_BYTES + 1)` to catch growth during read with `CFG_TOO_LARGE`, REV28-009). `StartupOutcome` never opens the DB until config validation succeeds; on violation it returns exit code 2 and `<code> <path>: <reason>` lines (SC-023, REV28-007). Reload applies `try_reload` to a clone of active config, prepares the pool diff (remove -> add -> resize; new workers named `<orca_repo_id>-w<n>`) atomically via `prepare_batch`, commits alongside `scheduler_meta.config_hash`, and only then swaps active config. On failure, domain tables stay untouched and only the counter (`config_reload_failures`), audit row (`ConfigReloadRejected`), and `ReloadFailed` Outbox notice are recorded (SC-025, SC-036, Q-3c-1). `Restarted` right after startup reconciles pools with the same diff and fails fast with `fatal` if reconciliation cannot proceed (for example, an offline config edit trying to remove or shrink a pool with `Busy` workers).

### 4.2 Persistent Store Design (SQLite WAL + Transactional Outbox)

#### Rationale

For a single-host `launchd` daemon, SQLite (`journal_mode = WAL`, `synchronous = FULL`, `foreign_keys = ON`) is the minimal store providing ACID transactions, crash resilience, monotonic `FencingEpoch` persistence, single-source-of-truth `pause` state, and lossless side-effect delivery (`REQ-WS-033`).

#### Table Overview

The authoritative schema is `SCHEMA_DDL` in `crates/worksteal-runtime/src/storage/schema_ddl.rs`. Every table is created `STRICT` and initialized at startup (no migrations while pre-release).

| Table | Primary Key / Constraints | Stored Data |
| --- | --- | --- |
| `scheduler_meta` | `id = 1 CHECK (id = 1)`, trigger `scheduler_meta_epoch_monotonic` (`ABORT` on `next_epoch` regression) | `next_epoch INTEGER NOT NULL CHECK (>= 1)` (monotonic counter, `<= i64::MAX` boundary-checked), `global_paused INTEGER NOT NULL`, `config_hash TEXT NOT NULL`, `commit_seq INTEGER NOT NULL` (committed step count used for optimistic concurrency on `PreparedStep`), `orca_run_id TEXT` (Orca Run owning active deliveries; checked at production startup against `orca run-current`; if unfinished launch commands started under a different Run remain [`SpawnWorker` / `ResumeWorker` in `in_flight` or `failed_retry`; never-sent `pending` rows have no idempotency marker in the old Run and are excluded per REV47-001], startup halts with exit code 3; recovery stops the daemon and runs `worksteal acknowledge-orca-run`, recording the current Run and audit event only after prior owners are reconciled and retrying gate recording for confirmed-exited gated launches; if none remain, records the current Run; closes the double-launch window because `ws-idem:` markers are searchable only within their Run per REV46-006; `--dry-run` never writes) |
| `repo_state` | `repo_id TEXT PRIMARY KEY`, `repo_key INTEGER NOT NULL UNIQUE` | `max_workers INTEGER NOT NULL CHECK (BETWEEN 1 AND 64)`, `paused INTEGER NOT NULL`, `last_sync_at INTEGER` |
| `worker_slots` | `(repo_id, worker_id) PRIMARY KEY`, `worker_key INTEGER NOT NULL UNIQUE` (unique across pools), `UNIQUE (repo_id, slot_order)` | `slot_order INTEGER` (order in `RepoPool.slots`), `state TEXT` (`Idle` / `Busy` / `Draining` / `Faulted`), `current_task TEXT` |
| `tasks` | `(repo_id, task_key) PRIMARY KEY`, `CHECK (length(task_key) = 26 AND task_key GLOB '[0-7]*')`, `UNIQUE (repo_id, task_order)`, partial unique index `tasks_active_pr` (`UNIQUE (repo_id, pr_number) WHERE pr_number IS NOT NULL AND state != 'Completed'`) | `task_order INTEGER` (order in `RepoPool.tasks`), `parent_issue INTEGER`, `state TEXT NOT NULL`, `priority_tier INTEGER NOT NULL`, `override_priority INTEGER`, `excluded_locally INTEGER NOT NULL`, `excluded_by_label INTEGER NOT NULL`, `pr_number INTEGER`, `pr_updated_at INTEGER`, `pr_merged_at INTEGER`, `unclosed_issue_notified INTEGER NOT NULL DEFAULT 0`, `attempts INTEGER NOT NULL`, `next_retry_at INTEGER`, `last_webhook_observed_at INTEGER`, `last_github_updated_at INTEGER`, `last_observed_github_state TEXT` (`Ejected(reason)` stored as `Ejected:<reason>`) |
| `task_issues` | `(repo_id, task_key, issue_number) PRIMARY KEY`, `FOREIGN KEY (repo_id, task_key) REFERENCES tasks ON DELETE CASCADE`, partial unique index `task_issues_active` (`UNIQUE (repo_id, issue_number) WHERE is_active = 1`), triggers `tasks_sync_issue_activity`, `task_issues_activity_consistent`, `task_issues_activity_consistent_on_update` | `is_active INTEGER NOT NULL` (always matches `tasks.state != 'Completed'`; synchronized by `AFTER UPDATE OF state ON tasks`, and `ABORT`ed on mismatch during insert or update of `repo_id`, `task_key`, or `is_active`, including moving a row to another task; enforces active issue exclusivity at the DB layer) |
| `task_blockers` | `(repo_id, task_key, issue_number) PRIMARY KEY`, `FOREIGN KEY ... ON DELETE CASCADE` | Normalized table for `blocked_by_issues` (primary key guarantees deduplicated ascending order with no JSON parse failure mode) |
| `leases` | `(repo_id, task_key) PRIMARY KEY`, `UNIQUE (repo_id, worker_id)`, `epoch INTEGER NOT NULL UNIQUE`, triggers `leases_epoch_below_next`, `leases_epoch_below_next_on_update` (`ABORT` if `epoch >= scheduler_meta.next_epoch`) | `worker_id TEXT NOT NULL` (foreign key to `worker_slots`), `effective_activity_at INTEGER NOT NULL`, `grace_deadline INTEGER`, `worktree_path TEXT` (non-domain column carried over when rewriting a lease for the same task and epoch) |
| `local_deques` | `(repo_id, worker_id, seq) PRIMARY KEY`, `UNIQUE (repo_id, task_key)` (unique across all slots) | `task_key TEXT NOT NULL` |
| `global_queue_entries` | `(repo_id, seq) PRIMARY KEY`, `UNIQUE (repo_id, task_key)` | `GlobalPriorityQueue.entries` preserving FIFO order within each tier |
| `worker_dispatches` | `(repo_id, worker_id, epoch) PRIMARY KEY`, index `worker_dispatches_task (repo_id, task_key, epoch)` | `task_key TEXT NOT NULL CHECK (length(task_key) = 26)` (looks up latest owning worker and epoch per task), `dispatch_id TEXT` and `worktree_path TEXT` (inserted empty when launch enters delivery and filled once launch is confirmed so prior ownership survives crashes before reply persistence), `request_id`, `started_at` (external launch idempotency and D3/Q13 prior-owner lookup) |
| `handover_plans` | `(repo_id, task_key) PRIMARY KEY` | Reservation table for worktree inspection results (`worktree_state`, `safe4`, `decision`, and other Shell state outside Core). Stage 3c carries inspection results on `Launch` payloads and audit rows instead of using this table; rows are deleted on pool removal |
| `outbox_entries` | `idempotency_key TEXT PRIMARY KEY`, `UNIQUE (commit_seq, effect_index)`, partial index `outbox_entries_open` (unfinished rows) | `commit_seq` and `effect_index` (delivery order: domain commit sequence for domain commits, or next free slot at current `commit_seq` for Shell-only small transactions), `repo_id TEXT`, `task_key TEXT`, `epoch INTEGER`, `effect_type TEXT` (`SpawnWorker` / `ResumeWorker` / `InterruptWorker` / `NotifyLieutenant`; Q13 interrupts use `InterruptWorker`, and handover / reload-failure / abandoned-delivery notices use `NotifyLieutenant`), `payload_json TEXT` (single JSON representation of `OutboxPayload`, storing external worker/task IDs and launch worktree assignment and model so restarts restore identical values), `status TEXT` (`pending` / `in_flight` / `delivered` / `failed_retry` / `dead_letter` / `superseded`; `pending` at commit), `attempt INTEGER NOT NULL CHECK (attempt >= 0)` (`0` at commit), `next_at INTEGER`, `last_error_code TEXT`, `created_at INTEGER` (Transactional Outbox) |
| `webhook_dedup` | `delivery_id TEXT PRIMARY KEY` | `received_at INTEGER NOT NULL`, `payload_hash TEXT NOT NULL` (delivery IDs are namespaced by source repo; completed markers past retention TTL are pruned) |
| `issue_observations` | `(repo, number) PRIMARY KEY` | Owning task, open/closed state, GitHub updated timestamp, and fetch start timestamp (Section 4.7) |
| `webhook_refetch` | `delivery_id TEXT PRIMARY KEY` (foreign key to `webhook_dedup`) | Source repo, target issues/PR, task, reception generation, required fetch start time, and targets already applied via other responses (Section 4.7) |
| `audit_events` | `id INTEGER PRIMARY KEY AUTOINCREMENT`, `CHECK (task_key IS NULL OR length(task_key) = 26)` | `commit_seq INTEGER`, `occurred_at INTEGER`, `repo_id TEXT`, `task_key TEXT`, `epoch INTEGER`, `event_type TEXT` (domain event names; gateway operations `GatewayPoolAdded`, `GatewayPoolRemoved`, `GatewayMaxWorkersReloaded`, `GatewayWorkerRegistered`, `GatewayGlobalPauseChanged`, `GatewayHostBudgetChanged` (written only when the sampled budget flips `allows_dispatch`, not for every sample); or Shell events `TransitionRejected`, `ConfigReloadRejected`, `WorktreeHandoverEscalated`, `WorktreeInspectionRequested`, `PoolReconciliationRejected`, `GitHubFetchFailed`, `WebhookUnknownRepo`, `GateRecordStartFailed`, `LaunchSupersededAfterAttempt`; count of `ConfigReloadRejected` rows continues the reload-failure notice sequence across restarts), `summary TEXT` (JSON with integer keys resolved to `repo_id`, `worker_id`, and ULID; never contains secrets or diff bodies) |

`SqliteStore::open` first identifies the DB via `PRAGMA application_id = 0x57535431` (`'WST1'`), `PRAGMA user_version = 8` (`2` made `worker_dispatches.dispatch_id` nullable and added `worktree_path`; `3` added `scheduler_meta.orca_run_id`; `4` added `webhook_refetch` linked to dedup markers; `5` added `issue_observations`; `6` added per-delivery minimum issue updated timestamp; `7` added per-issue reception-time owner and PR evidence target; `8` persisted issues whose owner changed after reception of a pending delivery, preserving that ownership-change marker even upon unowned observations; version `<= 7` is rejected as `ForeignDatabase`), and `sqlite_schema` count. Foreign databases are rejected with `ForeignDatabase` without modifying a single byte (not even switching to WAL). Only after identification succeeds does each connection set and read back `journal_mode = WAL` (halting if not `wal`), `synchronous = FULL`, `foreign_keys = ON`, and `trusted_schema = OFF`, halting with `PragmaMismatch` on any mismatch. The owner-lookup index `outbox_entries_owner` is part of the canonical schema, and existing DBs verify the full schema fingerprint including indexes before enabling WAL, then configure `busy_timeout`. Existing DBs compare `sqlite_schema` definitions against `SCHEMA_DDL` and halt with `STORE_SCHEMA_MISMATCH` on drift. All store initialization failures fail fast with exit code 3. Parent directories are created with mode `0700` on Unix. `scheduler_meta.config_hash` initializes to empty string and is updated explicitly by the config-apply entrypoint (Stage 3c). `SqliteStore::load` reads all tables in a single read transaction (`BEGIN DEFERRED`) and returns a consistent snapshot.

#### `CoreGateway` and Copy-Apply-Swap

- Only `CoreGateway` in `crates/worksteal-runtime/src/core_gateway.rs` may own `SchedulerState`. It exposes only `&SchedulerState` externally, and all mutations go through `GatewayCommand` (carrying only keys, scalars, and observations, never aggregate values).
- Each step follows `CoreGateway::prepare` (clones affected pools, applies the transition, and returns `PreparedStep` holding the updated pools, `next_epoch`, events, effects, and staged intern table without mutating `self`) -> `SqliteStore::commit` (persists in one transaction and returns proof `PersistedStep` only on success) -> `CoreGateway::commit` (accepts only `PersistedStep` and swaps in-memory state). Because only `storage` and dry-run `DryRunSink` (`PersistedStep::planned` strictly for planning) can construct `PersistedStep`, mutating production memory with an unpersisted step is prevented by the type system. `SqliteStore::commit(step, &CommitBatch)` writes Shell rows (Outbox rows, row status transitions, audit rows, dispatch history, webhook dedup records, `config_hash`) in the same transaction and returns a `CommitReceipt` listing any rows skipped due to existing idempotency keys. On persistence failure, `SqliteStore::commit` returns the error and the original `PreparedStep`, leaving memory unchanged bit for bit.
- `PreparedStep` records the preparation-time `commit_seq`. Both `SqliteStore::commit` (`UPDATE scheduler_meta ... WHERE commit_seq = <base>`) and `CoreGateway::commit` (comparing against its own `commit_seq`) reject stale-base steps with `StaleStep`.
- `SqliteStore::open` assigns a unique store instance identifier stamped onto `PreparedStep` via `load` -> `CoreGateway::hydrate`. `SqliteStore::commit` refuses steps from a gateway hydrated from another store, and `CoreGateway::commit` refuses steps persisted in another store (`ForeignStep`), preventing cross-store corruption even when two empty DBs share the same `commit_seq`. Because the instance identifier is not domain state, equality between two hydrated gateways compares `scheduler()`, `interns()`, and `commit_seq()`.
- `CoreGateway` owns `KeyInternTable` (`RepoId <-> RepoKey`, `WorkerId <-> WorkerKey`), retaining only mappings for pools and slots present after transition (persisted authoritatively in `repo_state.repo_key` and `worker_slots.worker_key`). Keys allocated during pool addition or worker registration are staged in a clone via `KeyInternTable::begin_staging` (`InternStaging`), carried on `PreparedStep`, and finalized in `CoreGateway::commit`; preparation or persistence failure discards the staged keys.
- `CoreGateway::prepare_batch` applies a sequence of commands atomically (all-or-nothing, used for config reloads and startup pool reconciliation). At most one pool may emit events or effects per batch (`MixedOutcomes`). `TickCommand::ScheduleOne { worker }` tries `schedule_next` and, if nothing was assigned and the slot remains idle, falls through to `steal_task` within the same preparation (issuing at most one epoch). `plan_schedule` simulates one assignment without committing and returns its effects (`PoolControl::PlanSchedule`).
- At startup, `CoreGateway::hydrate` builds `SchedulerState::new(host_budget, persisted_next_epoch)` from the row DTOs returned by `SqliteStore::load` (`HydrationInput`, without constructing domain aggregates in storage) and passes each pool through `add_pool`. If rejected with `DuplicateRepoKey`, `DuplicateWorkerKey`, `StaleEpoch`, or `PoolNotWellFormed`, the Shell prints diagnostics listing every violated condition and exits with code 3 (no automatic repair). Because `host_budget` is volatile and unpersisted, the caller initializes it to a fail-safe value.

#### Transaction Boundaries, Transactional Outbox, and Crash Recovery

- State transitions, `task_issues` inserts and `is_active` updates, lease updates, `next_epoch` increments, `audit_events` appends, and pending `DomainEffect` inserts into `outbox_entries` (Transactional Outbox) always commit atomically inside a single SQLite transaction (`BEGIN IMMEDIATE`).
- Write order: update `scheduler_meta` (`next_epoch`, `global_paused`, `commit_seq + 1`) first so new leases whose epoch equals the old `next_epoch` satisfy `leases_epoch_below_next`; then delete affected pool rows child-to-parent and reinsert parent-to-child (because `UNIQUE` constraints on `seq`, `task_order`, and `slot_order` are checked per statement and row-by-row compaction causes transient collisions).
- `outbox_entries` idempotency keys: `SpawnWorker` / `ResumeWorker` use `spawn:{repo_id}:{task_ulid}:{epoch}`; `InterruptWorker` uses `interrupt:{repo_id}:{task_ulid}:{stale_epoch}` (shared format across domain expiry and Q13 handover so overlapping interrupts collapse into one row); `NotifyLieutenant` uses `notify:{repo_id}:{task_ulid}:{reason}:{commit_seq}:{effect_index}`; Q13 handover notices use `handover:{repo_id}:{task_ulid}:{new_epoch}`; reload-failure notices use `reload-failed:{active_hash}:{attempt_seq}` (`attempt_seq` continues from the count of `ConfigReloadRejected` audit rows); abandoned-delivery notices use `dead-letter:{original_key}`; and abandoned-refetch notices use `snapshot-unavailable:{repo_id}:{task_ulid}`. All fit within the 512-byte `IdempotencyKey` limit (longest standard key 258 bytes, dead-letter notice 270 bytes, verified by tests).
- During normal operation, the Outbox dispatcher executes `outbox_entries` (`status = 'pending'`) against external adapters with idempotency keys immediately after commit, transitioning status through `in_flight`, `delivered`, `failed_retry` (updating `attempt` and `next_at`), `dead_letter` (on limit), or `superseded` (for invalidated launches). Under `--dry-run`, no transaction is written and only planned outcomes are output.
- If the daemon crashes right after commit and restarts, it restores `scheduler_meta.next_epoch` without rollback and redelivers all unfinished `outbox_entries` (`InterruptWorker`, `SpawnWorker`, `NotifyLieutenant`, and similar) with their idempotency keys so side effects are never permanently lost.
- Pool removal (`PoolCommand::Remove`) deletes rows from `repo_state`, its child tables (`worker_slots`, `tasks`, `task_issues`, `task_blockers`, `leases`, `local_deques`, `global_queue_entries`), and `handover_plans` (RR27-003). In the same transaction, unfinished (`pending`, `in_flight`, `failed_retry`) launch commands (`SpawnWorker` / `ResumeWorker`) for that pool become `superseded`, while `InterruptWorker` and `NotifyLieutenant` rows remain for delivery because an expired prior worker may still be running even when no `Busy` workers remain and notices must still reach the responsible Orca Bot. `worker_dispatches` rows are retained for audit/history, and completed `outbox_entries` and `audit_events` rows are never deleted.
- `UNIQUE (repo_id, worker_id)`, `leases.epoch` `UNIQUE`, active `task_issues` partial unique index, active `tasks.pr_number` partial unique index, the `next_epoch` monotonic trigger, lease epoch triggers, and `worker_slots.worker_key` `UNIQUE` provide defense-in-depth at the DB layer against double assignment, duplicate issue ownership, duplicate PR linking, epoch regression, and cross-pool worker collisions.
- **Integer boundary convention:** When persisting `FencingEpoch(u64)`, timestamps, and issue/PR numbers into SQLite `INTEGER` (signed 64-bit `i64`), the persistence boundary enforces `<= i64::MAX` to prevent sign flip and rejects negative values on read as corruption. `TaskKey { hi: u64, lo: u64 }` is stored as a normalized uppercase 26-character ULID (`TEXT`), avoiding signed 64-bit integer limits.

### 4.3 `syn` AST Linter (`worksteal-lint`) Inspection Rules

| Rule ID | Target Crates | Check |
| --- | --- | --- |
| `WS-LINT-001` | `worksteal-domain` | Prohibits importing or calling `std::io`, `std::fs`, `std::net`, `std::process`, `std::env`, `std::time` |
| `WS-LINT-002` | `worksteal-domain` | Prohibits `Cell`, `RefCell`, `UnsafeCell`, `Mutex`, `RwLock`, `Atomic*`, `Rc`, `Arc` |
| `WS-LINT-003` | `worksteal-domain` | Prohibits `unsafe` blocks, `unsafe fn`, and `unsafe impl` |
| `WS-LINT-004` | `worksteal-domain` | Prohibits `f32` and `f64` |
| `WS-LINT-005` | `worksteal-domain` | Prohibits `dyn ` trait objects |
| `WS-LINT-006` | All crates | Prohibits `#[allow(...)]` lint suppression without an approval comment, and prohibits `unwrap()`, `expect()`, and `todo!()` in production code (excluding tests) |
| `WS-LINT-007` | `worksteal-runtime` | Prohibits embedding destructive command arguments such as `git push --force` or `-f` |
| `WS-LINT-008` | All crates | Enforces one file per public domain type (preventing oversized files) |
| `WS-LINT-009` | `worksteal-domain` | Prohibits `String` / `str`, `Iterator` combinators (`.iter().any()`, `.map()`, `.filter()`, and similar), and high-level slice operations (`slice::sort`, `sort_unstable`, `Vec::dedup`, `slice::binary_search`, `slice::contains`, and similar), allowing only explicit index `while` loops for Aeneas compatibility |
| `WS-LINT-010` | `worksteal-runtime` / `worksteal-cli` (non-test code) | `core_state_confinement`: outside the allowlisted paths (`crates/worksteal-runtime/src/core_gateway.rs` and under `core_gateway/`), prohibits (a) `use` of any of the 26 public domain transition functions (regardless of prefix or rename), multi-segment path expressions to them, `use worksteal_domain::*`, and renaming `worksteal_domain` itself (`as`, `{self as ...}`, `extern crate ... as`); (b) method calls and UFCS calls to the 7 named methods (`register_worker`, `recover_faulted_worker`, `enqueue_local_task`, `add_pool`, `set_global_paused`, `set_host_budget`, `remove_pool`); (c) `&mut` references to any of the 8 aggregate types (`SchedulerState`, `RepoPool`, `Task`, `WorkerSlot`, `GlobalPriorityQueue`, `LocalDeque`, `Lease`, `RetryTracker`); and (d) struct literals and `::new` calls on those 8 types. Inside the allowlisted paths, (a') prohibits re-exporting transition names via `pub use` / `pub(crate) use` and public `type` aliases to aggregate types. Private aliases (`use ... as`, `type`) in the same file are resolved to a fixed point regardless of declaration order, rejecting re-exports via aliases and `&mut` aggregates in public signatures or fields (including function pointer parameters and return types). Modules, items, and items inside `impl` blocks marked `#[cfg(test)]` are treated as test code (`cfg(any(test, ...))` and `cfg(not(test))` count as production code). Absolute paths passed to the CLI are normalized relative to the working directory before allowlist matching. Generic method names such as `push_unique` are not blocked by name to avoid false positives on Shell types and are instead guarded by (c) and (d) |

Allowlisted paths are matched by normalized relative path with separator-delimited prefix (`crates/worksteal-runtime/src/core_gateway.rs` or `crates/worksteal-runtime/src/core_gateway/`), and loading an allowlisted file from outside via `#[path = "...core_gateway..."]` is also a violation. Outside the allowlist, renamed aggregate imports (`use worksteal_domain::{RepoPool as P}`) and `type` aliases (including private ones) whose RHS contains an aggregate are violations. Aggregate detection traverses types recursively (references, parentheses, slices, arrays, tuples, pointers, generic arguments) to catch forms like `&mut Vec<RepoPool>`. Qualified paths such as `<worksteal_domain::SchedulerState>::add_pool` are checked against (b) and (d) using the pair of `qself` type and trailing segment. Inside the allowlist, exposing `&mut` aggregates in any externally visible (`pub`, `pub(crate)`, and `pub(super)` in `core_gateway.rs` itself) function signature (including trait impls) or field, or publishing a `type` alias containing an aggregate, violates (a'). Expression macro bodies (`println!`, `format!`, `vec!`, `assert*!`, and similar) are inspected under the same rules whenever parseable as comma-separated expressions. `&mut` aggregate detection descends into closure and trait-object bounds (`impl FnOnce(&mut RepoPool)`, `Box<dyn FnMut(&mut RepoPool)>`), type parameter bounds and `where` clauses, associated type bindings (`Target = ...`), and type arguments to `DerefMut`, `AsMut`, and `BorrowMut`. Inside the allowlist, owning an aggregate in any externally visible field (including public enum variants) or implementing `Deref`/`DerefMut` whose `Target` contains an aggregate also violates (a'), and `pub(in ...)` is always treated as externally visible. `#[path]` attributes inside `cfg_attr` are also detected.

Because `WS-LINT-010` is a syntactic check via `syn`, paths requiring type inference, aliases defined in other files, `macro_rules!` bodies, code pulled in by `include!`, and macro bodies not parseable as expressions cannot be checked statically; those are enforced by type design (private fields on `CoreGateway` and `PersistedStep`) and code review.

The name sets for `WS-LINT-010` are defined as public constants in `tools/syn-check/src/rules/core_confinement.rs`, shared by both the rule and its drift test (`tools/syn-check/tests/core_confinement_drift_tests.rs`). The drift test recursively scans `crates/worksteal-domain/src/`, intersects with `pub use` in `lib.rs`, and verifies that the set of public free functions taking `&mut RepoPool` / `&mut SchedulerState` as their first parameter and public `&mut self` methods on `impl RepoPool` / `impl SchedulerState` matches the constants exactly (excluding helper functions in private module `pool_queries` via the intersection). Because the check is pure set membership, it is kept out of `tools/syn-check/judge` (the Lean proof and drift-gate target).

### 4.4 MBT and PBT Verification Boundary Design

- **ITF 1:1 MBT replay runner (`worksteal-runtime` test suite):**
  - Reads JSON traces generated by the Quint simulator (`quint run --out-itf` / `--mbt`) step by step and replays them against `worksteal-runtime` + `worksteal-domain` injected with a temporary SQLite WAL database and deterministic mock ports (`FakeClock`, `FakeGitHubPort`, `FakeOrcaPort`, `FakeGitPort`, `FakeHostBudgetPort`, `FakeNotifierPort`).
  - After each step, verifies through an abstraction function that all observable state (assigned task set, worker states, latest `epoch`, `Escalated` set, queue priority order, Outbox state) matches the ITF trace 1:1 (`REQ-WS-029`).
- **Boundary PBT (Property-Based Testing):**
  - **YAML config PBT:** Verifies no panics and deterministic validation errors for syntax corruption, anchor bombs, unknown keys, type mismatches, negative/zero values, forbidden models, and duplicate repositories / `orca_repo_id` / `local_clone_path` (see [config-schema.md](config-schema.md) Section 4).
  - **Raw webhook payload PBT:** Verifies no panics and idempotent convergence under invalid signatures, oversized bodies, missing fields, and duplicate or out-of-order event sequences.
  - **GitHub GraphQL JSON PBT:** Verifies no panics and safe convergence to `Blocked` / `Escalated` on null injection, empty pages, and cyclic DAG references (`A blocked by B` and `B blocked by A`).
  - **Crash-restart PBT (`tests/crash_restart.rs`, R1 to R8):** Exercises enqueue, assignment, completion report, failure, time advance, delivery, issue-close webhook observation, and reload (`max_workers` increase) across five crash points (`BeforeCommit`, `AfterCommitBeforeSwap`, `AfterInFlightBeforeDelivery`, `AfterDeliveryBeforeRecord`, `PersistSide`). Counts only crash points that actually fired, with a separate test verifying all five fire during active work. Existing R5 and R6 verify auditing or interruption after lost replies; Section 4.5 acceptance further verifies that crashing after persisting possible transmission start preserves the obligation and results in zero new sends before reconciliation.
  - **ULID boundary PBT:** Verifies panic-free strict rejection of lengths other than 26, forbidden non-Crockford-Base32 characters (`I`, `L`, `O`, `U`, and similar), and 128-bit overflow from leading characters `'8'` or higher, plus lossless round-trip and chronological lexicographic order preservation between valid ULID strings and `TaskKey { hi, lo }`.

### 4.5 Pre-Launch Final Authorization (SC-044)

Launches are tracked across four stages: preparing, possible transmission start, dispatch confirmed awaiting recording, and completed. Completing preparation or external queries alone never grants permission to transmit. The single writer serializes control inputs and final authorization in one order: any config reload, pause, authority, budget, or lease change arriving after preparation is applied first and checked against the pinned launch payload and current eligibility conditions. Gate verdicts bind to delivery key, epoch, and config version, and permits invalidated by concurrent changes are re-acquired.

The linearization point of final authorization is the durable commit of "possible transmission start" bound to the launch key, worktree, and epoch. If that commit fails, nothing is transmitted. Only the operation whose commit succeeds initiates launch transmission directly without accepting another input or running extra preparation. Any rejection before this commit causes zero transmissions and zero attempt consumption; any crash between this commit and external reply persistence reconciles under the same key. Neither an empty listing nor a terminal failure resets the row to not-started. Across restarts, reconciliation-derived and unknown-origin accounting waits hold all pools, while direct-reply accounting waits hold the same task and gated pools; the only operation allowed from an accounting-wait state is recording.

### 4.6 Pinning Notification Destinations on Stop Commands (SC-045)

Both domain-effect conversion and handover stop-command creation persist the source repository's notification destination alongside the command key, prior owner, and epoch. When a stop is abandoned, the same transaction copies that stored destination into the failure notice, and notice retries reuse that stored payload. Re-resolving the destination after re-registering a same-named repository or reordering config would lose the identity of the original owner. Legacy rows lacking a destination column are also recovered, pinning an explicit operational target when configured; otherwise the source repo, command key, and missing-destination state persist as unresolved with zero automatic sends.

### 4.7 Webhook Refetch and Completion (SC-046)

The reception transaction creates both the deduplication marker and the pending refetch obligation (delivery key, repo, target PR/issue set, reception order, and required freshness) atomically; neither can commit alone. When a fetch starts, it pins the obligation key, targets, and reception generation and carries them into the reply. Same-second deliveries are distinguished by reception order. A newly arrived delivery E3 creates a separate obligation even for the same target and is not satisfied by completion of an earlier E2.

Observation application and completion of its matching obligation commit in one transaction. Failures, partial responses, and stale fetches remain pending for refetch. When an older reply is discarded, that obligation may complete only if persisted state already confirms applied observations meeting the obligation's lower bound for every element of the target set; reply arrival time is never substituted for freshness. Restarts and due timers scan the pending set and refetch any fetched-but-uncommitted obligation. The deduplication TTL never applies to pending obligations, and post-TTL redeliveries converge through the existing obligation key and idempotent observation application.

Issue open/close state persists keyed by `(repo, number)` together with owning task, GitHub updated timestamp, and fetch start timestamp. For a task without a linked PR, closing some, the last, or all linked issues preserves its links, owner, lease, epoch, and state; post-merge issue closure verification, grace notification, and worker completion reports keep their existing rules. Closures of unowned issues never create tasks. Per-target application is checked against the delivery and generation pinned at fetch start; partial responses still advance unaffected tasks while leaving unapplied target obligations pending, and a closure older than a reopen never overwrites evidence.

A new delivery overlapping existing targets updates the required fetch timestamp only for the overlapping issues. Reconciliation checks the source delivery key, immutable reception order, and issuance generation; verifying evidence for an earlier obligation inspects every target's applied marker, ownership, and stored fetch timestamp. Reception order disambiguates same-second notices, while GitHub updated timestamp prevents open/close regressions on the same issue. On restart, unfetched obligations have priority, followed by due-time order at up to 8 fetches per round.

When a discarded earlier fetch reports a newer GitHub updated timestamp for an issue, that timestamp is recorded as the required updated-timestamp floor on the earlier delivery; a subsequent delivery's fetch timestamp alone does not satisfy that floor. Polling and closure checks also verify per-target freshness and commit adopted observations, label changes, and state transitions in one transaction.
