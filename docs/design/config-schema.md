# YAML Configuration Schema Specification: `worksteal.yaml`

> Language: **English** | [日本語](config-schema.ja.md)

- Target filename: `worksteal.yaml`
- Current schema version: `schema_version: 1`
- Target repository: `https://github.com/ideo-plus/worksteal`
- Related issues: `https://github.com/ideo-plus/worksteal/issues/2`, `https://github.com/ideo-plus/worksteal/issues/9` (parent issue: `https://github.com/ideo-plus/worksteal/issues/1`)
- Upstream requirements specification: [docs/spec/srs.md](../spec/srs.md)
- Domain design: [docs/design/domain-and-crates.md](domain-and-crates.md)

---

## 1. Design Principles

1. **Single Declarative Configuration**: Declare all repository pools, slot limits, allowed models, composite heartbeats, retry/backoff settings, webhook and polling settings, and global host resource limits managed by one daemon in `worksteal.yaml` (`REQ-WS-031`).
2. **Strict Rejection of Unknown Keys (`deny_unknown_fields`)**: Reject every key not defined in the schema so typos are never silently ignored.
3. **No Plaintext Secrets**: Never write tokens or webhook shared secrets directly into `worksteal.yaml`. Specify only the referenced environment variable name (for example, `secret_env: WORKSTEAL_WEBHOOK_SECRET`).
4. **Type Conversion at the Boundary**: Validate decimal values in YAML (such as `max_kern_num_files_ratio`) at the `worksteal-runtime` configuration parser boundary, and deterministically convert them to integer `Permille` (`0..=1000`) before passing them to the Functional Core.

---

## 2. Complete Specification of All Sections and Fields

### 2.1 Root and `daemon`

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `schema_version` | integer | Required | None | Only `1` is allowed | Missing, non-integer, or value other than `1` | `REQ-WS-031` |
| `daemon.mode` | string | Optional | `"launchd"` | `"launchd"` \| `"foreground"` | String outside the enum | `REQ-WS-001` |
| `daemon.work_dir` | string | Required | None | Non-empty directory path. After lexical normalization (collapsing repeated `/`, `.`, and trailing `/`, without collapsing `..`), appending the longer socket filename `/worksteal.dry-run.sock` (23 bytes) must not exceed 103 bytes (the macOS `AF_UNIX` limit, so both production `/worksteal.sock` and `--dry-run` `/worksteal.dry-run.sock` can bind). Must be an absolute path on production daemon startup (a relative path fails with `CFG_FORBIDDEN_VALUE`, exit code `2`). Production uses `worksteal.sock` and `worksteal.lock`, observe mode uses `worksteal.observe.sock` and `worksteal.observe.lock`, and dry-run uses `worksteal.dry-run.sock` and `worksteal.dry-run.lock`, so they do not contend. The lock files are held with `flock` and are intentionally left in place after the daemon stops or fails to start (an empty file holds no lock; the next start reacquires it). Child worktrees live under `<work_dir>/worktrees/<orca_repo_id>/` | Empty string, embedded NUL byte, or socket path exceeding 103 bytes (`CFG_SOCKET_PATH_TOO_LONG`) | `REQ-WS-001` |
| `daemon.log_level` | string | Optional | `"info"` | `"error"` \| `"warn"` \| `"info"` \| `"debug"` \| `"trace"` | String outside the enum | `REQ-WS-030` |
| `daemon.log_format` | string | Optional | `"json"` | `"json"` \| `"pretty"`. The stage 3e daemon always emits single-line JSON; `"pretty"` passes validation and is ignored | String outside the enum | `REQ-WS-030` |
| `daemon.effects` | string | Optional | `"production"` | `"production"` \| `"observe"` \| `"dry_run"` (the YAML value is `dry_run`; the CLI flag is `--dry-run` and the socket is `worksteal.dry-run.sock`). Combined with the CLI flag (`--observe` or `--dry-run`) by taking the stricter stage (`dry_run` > `observe` > `production`), so a configured `dry_run` never reads external state even when `--observe` is passed. See §3.1 for each stage | String outside the enum (`CFG_INVALID_ENUM`) | `REQ-WS-002`, `REQ-WS-038` |
| `daemon.operations_bot` | string | Optional | None | Name of the operations Orca Bot that receives failure notifications for stop commands lacking a target. 1 to 64 characters, must not start with `-`, and must not contain whitespace or control characters (same rule as mail recipients) | Empty string, format violation, or non-string | `REQ-WS-020` |
| `daemon.tick_interval_sec` | integer | Optional | `10` | `1..=300` | `<= 0`, `>= 301`, or non-integer | `REQ-WS-001` |

Note: The shutdown deadline (`SIGTERM`, or `SIGINT` under `daemon.mode: foreground`) is 25 seconds from signal receipt. The signal thread first sets a shared stop flag so the event loop detects shutdown with a single atomic read even if the loop's inbound channel is full. After shutdown is signaled, regardless of remaining deadline time, the daemon starts no new step, no new delivery, and no unstarted stage of a launch command (creating a child worktree, installing hooks, or calling `start_worker`). An expired deadline (0 remaining) is covered by this rule. After `start_worker` returns a launch response, recording it (`record_start`) and committing the results of already executed deliveries into the core are not aborted, preventing orphaned launch commands whose responses were lost. In the final commit pass after observing shutdown, `hold_dispatch` is set so rows that become due during that commit stay `pending` (RRR46-002). Only unexecuted rows that `dispatch_due` already marked `InFlight` in the step immediately before shutdown remain `InFlight` and are retried on restart recovery (`FailedRetry`), consuming one attempt (REV47-009). The daemon also checks for shutdown after `task-list` (which checks the Orca idempotency marker) and right before calling `worker-start`. Multi-page lookups can stop before fetching the next page. Stopping during lookup does not consume a delivery attempt. A delivery whose launch request was sent but whose response was lost is not aborted even on its final attempt; after restart, the daemon checks the same marker before issuing a new launch. For already launched operations, the daemon processes the launch response (up to 60 seconds) and gate recording (30 seconds) consecutively, committing results to SQLite before the next external operation. The generated plist sets `ExitTimeOut` to 330 seconds. The longest write phase without a shutdown check is Git hook installation (8 calls x 30 seconds), plus the 60-second SQLite lock wait ceiling, 25 seconds of shutdown budget, and 5 seconds of margin. This budget covers delivery side effects and their commit; it does not guarantee graceful exit if GitHub read pagination or the disk itself hangs.

Note: `pause` state has SQLite WAL (`scheduler_meta.global_paused` and `repo_state.paused`) as its single source of truth; no separate file is used (`REQ-WS-003`, `REQ-WS-033`).

### 2.2 `global_limits` (Global Host Resource Limits)

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `global_limits.max_kern_num_files_ratio` | number | Optional | `0.50` | `0.05 <= x <= 0.80`, at most 3 decimal places (converted strictly at the boundary to `Permille = round(x * 1000)` in `50..=800`. A fourth or further decimal digit is rejected, including trailing zeros such as `0.5000`) | `NaN`, `Inf`, `< 0.05`, `> 0.80`, more than 3 decimal places, or non-number | `REQ-WS-007` |
| `global_limits.max_concurrent_lean_builds` | integer | Optional | `1` | `1..=16` | `<= 0` or `>= 17` | `REQ-WS-007` |
| `global_limits.max_concurrent_apalache_runs` | integer | Optional | `1` | `1..=16` | `<= 0` or `>= 17` | `REQ-WS-007` |
| `global_limits.heavy_queue.enabled` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-007`, `REQ-WS-015` |
| `global_limits.heavy_queue.binary_path` | string | Optional | `"heavy-queue"` | Non-empty when `enabled=true` | Empty string when `enabled=true` | `REQ-WS-015` |
| `global_limits.heavy_queue.status_timeout_sec` | integer | Optional | `5` | `1..=60` | `<= 0` or `>= 61` | `REQ-WS-015` |

### 2.3 `storage` (Persistent Store)

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `storage.sqlite_path` | string | Required | None | Non-empty path (relative paths resolve against `daemon.work_dir`; parent directory must be creatable) | Empty string or `":memory:"` in production | `REQ-WS-033` |
| `storage.wal_mode` | boolean | Optional | `true` | Only `true` is allowed (`false` rejects startup) | `false` (violates crash-durability requirement) | `REQ-WS-033` |
| `storage.busy_timeout_ms` | integer | Optional | `5000` | `100..=60000` | `<= 99` or `>= 60001` | `REQ-WS-033` |
| `storage.retention_days` | integer | Optional | `30` | `1..=365` | `<= 0` or `>= 366` | `REQ-WS-033` |
| `storage.webhook_dedup_ttl_sec` | integer | Optional | `86400` | `300..=2592000` (retention TTL for `webhook_dedup`; late redeliveries after TTL expiry are still absorbed by the idempotent transition function) | `<= 299` or `>= 2592001` | `REQ-WS-010`, `REQ-WS-033` |
| `storage.snapshot_interval_sec` | integer | Optional | `300` | `30..=86400` | `<= 29` or `>= 86401` | `REQ-WS-033` |

### 2.4 `webhook` (Local Webhook Listener)

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `webhook.enabled` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-010` |
| `webhook.bind_addr` | string | Optional | `"127.0.0.1"` | Loopback IP only (IPv4 `127.0.0.0/8` or IPv6 `::1`). IPv4-mapped IPv6 addresses (`::ffff:127.0.0.1`) are rejected | `0.0.0.0` or any non-loopback IP (rejected by default) | `REQ-WS-010` |
| `webhook.port` | integer | Optional | `18765` | `1024..=65535` (must not collide with `metrics.port`) | `<= 1023`, `>= 65536`, or port collision | `REQ-WS-010` |
| `webhook.secret_env` | string | Conditionally required | None | When `enabled=true`, environment variable name matching `[A-Z_][A-Z0-9_]*` | Invalid environment variable name format, raw secret written inline, or unset environment variable | `REQ-WS-010` |
| `webhook.max_body_bytes` | integer | Optional | `1048576` | `1024..=10485760` (1 KiB to 10 MiB) | Out of range | `REQ-WS-010` |
| `webhook.orca_forward_source` | string | Optional | `"orca-github-events"` | Non-empty forwarding source identifier | Empty string | `REQ-WS-010` |

### 2.5 `polling` (Periodic GraphQL Polling)

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `polling.enabled` | boolean | Optional | `true` | `true` \| `false` (`webhook.enabled=false` and `polling.enabled=false` together is forbidden) | Both observation channels disabled simultaneously | `REQ-WS-010` |
| `polling.interval_sec` | integer | Optional | `60` | `10..=3600` | `<= 9` or `>= 3601` | `REQ-WS-010` |
| `polling.timeout_sec` | integer | Optional | `30` | `5..=300` and `timeout_sec < interval_sec` | Out of range or `timeout_sec >= interval_sec` | `REQ-WS-010` |
| `polling.backoff_initial_sec` | integer | Optional | `15` | `1..=600` | `<= 0` or `>= 601` | `REQ-WS-010` |
| `polling.backoff_max_sec` | integer | Optional | `600` | `backoff_initial_sec <= backoff_max_sec <= 3600` | Upper bound below initial bound or out of range | `REQ-WS-010` |
| `polling.auth_source` | string | Optional | `"gh_cli"` | `"gh_cli"` (`gh` CLI credentials) \| `"token_env"` | String outside the enum | `REQ-WS-010` |
| `polling.token_env` | string | Conditionally required | None | When `auth_source == "token_env"`, environment variable name matching `[A-Z_][A-Z0-9_]*` | Invalid environment variable name format, raw token written inline, or unset environment variable | `REQ-WS-010` |

Each successful poll of a repository writes one `info` structured log line `{"event":"poll_completed","repo":…,"issues":<count>,"pull_requests":<count>,"duration_ms":…}` (the counts are the open issues and pull requests in the snapshot, including 0). A failed poll writes `port_failed` with `port: "gh"` and increments `worksteal_github_poll_failures_total`.

### 2.6 `metrics` (Prometheus Metrics)

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `metrics.enabled` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-030` |
| `metrics.bind_addr` | string | Optional | `"127.0.0.1"` | Any valid IPv4 or IPv6 address (default `"127.0.0.1"`, including explicit LAN/VPN addresses such as `"10.0.1.20"` or `"0.0.0.0"`) | Invalid IP address string or empty string | `REQ-WS-030` |
| `metrics.port` | integer | Optional | `19108` | `1024..=65535` (must not collide with `webhook.port`) | Out of range or port collision | `REQ-WS-030` |
| `metrics.path` | string | Optional | `"/metrics"` | Non-empty ASCII path starting with `/` | Does not start with `/` or contains whitespace | `REQ-WS-030` |

Exposed metric names (all prefixed with `worksteal_`):
- `worksteal_active_workers{repo}` (Gauge)
- `worksteal_queue_depth{repo,tier}` (Gauge. Emits all 4 `tier` values for every configured repository even when the count is 0. `tier` uses snake_case and maps to the control protocol's kebab-case `priority` as follows: `merge_queue_recovery` = `merge-queue-recovery`, `stale_pr_recovery` = `stale-pr-recovery`, `bug_first` = `bug-first`, `normal` = `normal`)
- `worksteal_steals_total{repo,reason}` (Counter)
- `worksteal_stale_epoch_rejections_total{repo}` (Counter)
- `worksteal_escalations_total{repo,reason}` (Counter)
- `worksteal_config_reload_failures_total` (Counter)
- `worksteal_host_kern_num_files_permille` (Gauge)

Additional series (added in stage 3e; label values are restricted to fixed enums and validated `repositories[].repo` values, never task ULIDs, issue/PR numbers, worker IDs, paths, or error strings):
- `worksteal_webhook_requests_total{result}` (Counter. `result` is one of the mutually exclusive values `accepted`, `duplicate`, `ignored`, `bad_signature`, `too_large`, `bad_request`, or `busy`. `accepted` counts deliveries newly accepted by the core, `duplicate` counts redeliveries of the same `X-GitHub-Delivery`, and `ignored` counts out-of-scope events such as `ping`. Every HTTP 202 response increments exactly one of those first three values)
- `worksteal_github_poll_failures_total{repo,kind}` (Counter. `kind` is one of `unavailable`, `rate_limited`, `malformed`, `rejected`, or `incomplete`)
- `worksteal_github_rate_limit_remaining` (Gauge. Minimum across all polling channels; omitted until first observed)
- `worksteal_start_gate_denials_total{repo,reason}` (Counter. `reason` is one of the 6 `GateDenial` variants)
- `worksteal_outbox_entries{status}` (Gauge. `status` is one of the 6 Outbox states. If a scrape cannot read rows from the database, it responds with HTTP 503 and the daemon keeps running)
- `worksteal_host_active_lean_builds` and `worksteal_host_active_apalache_runs` (Gauge)
- `worksteal_host_sample_failures_total{source}` (Counter. `source` is one of `sysctl`, `heavy_queue`, or `lsof`)

Series with zero values: families whose label values come from a fixed enum (`queue_depth`, `webhook_requests_total`, `host_sample_failures_total`, `outbox_entries`) emit every label value even when it is 0, and `active_workers` emits every configured repository. Counters whose labels are recorded per occurrence (`steals_total`, `stale_epoch_rejections_total`, `escalations_total`, `start_gate_denials_total`, `github_poll_failures_total`) emit only their `# HELP` and `# TYPE` lines until the first increment of a label set; a missing series means 0. Unlabelled series (`config_reload_failures_total`, `host_kern_num_files_permille`, `host_active_lean_builds`, `host_active_apalache_runs`) are always emitted, and `github_rate_limit_remaining` is omitted until first observed.

A configuration with a non-loopback `metrics.bind_addr` passes schema validation, but because the stage 3e `/metrics` listener shares the loopback-only HTTP listener used for webhooks, a production daemon exits on startup with `CFG_FORBIDDEN_VALUE` (exit code `2`, before touching the DB, socket, or Orca). Non-loopback exposure is designed separately. The listener itself also refuses to bind to non-loopback addresses (defense in depth).

The `/metrics` listener returns 200 for `GET <metrics.path>`, 404 for other paths, and 405 (`Allow: GET`) for `POST`. Methods other than `GET` and `POST` (such as `HEAD` or `PUT`) return 501 first at the listener layer.

### 2.7 `repositories[]` (Per-Repository Pool Definitions)

`repositories` must be an array with at least one element (an empty array is rejected). Duplicate `repo` (`owner/repo`) entries are forbidden.

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `repositories[].repo` | string | Required | None | `owner/repo` format, unique within the array | Invalid format or duplicate repository | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].orca_repo_id` | string | Required | None | Non-empty Orca Repo UUID, unique within the array | Empty string, embedded whitespace, or duplicate `orca_repo_id` | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].local_clone_path` | string | Required | None | Non-empty path to the primary local clone (must be absolute on production daemon startup; a relative path fails with `CFG_FORBIDDEN_VALUE`, exit code `2`). Stored as written and checked for uniqueness within the array after lexical normalization (also used for `config_hash` and reload diffs) | Empty string, embedded NUL byte, path that normalizes to empty (`.`, `./`, `a/..`), or duplicate `local_clone_path` | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].lieutenant_bot` | string | Required | None | Non-empty identifier of the responsible Orca Bot | Empty string | `REQ-WS-026` |
| `repositories[].max_workers` | integer | Required | None | `1..=64` (`MaxWorkers`) | `<= 0`, `>= 65`, non-integer, or shrinking below `current_busy_count` on `reload` | `REQ-WS-006`, `REQ-WS-031`, `REQ-WS-032` |
| `repositories[].allowed_agents` | string[] | Required | None | Array of one or more non-empty strings (for example, `["antigravity"]`). Because the stage 3e daemon launches with a single agent, the first element must match across all repositories in production mode (a mismatch fails on both startup and reload with `CFG_INCONSISTENT`) | Empty array or empty element | `REQ-WS-005` |
| `repositories[].allowed_models` | string[] | Required | None | 1 to 64 entries, each at most 256 bytes, none matching any `forbidden_models` pattern (case-insensitive glob match) for the same repository | Empty array, 65 or more entries, entry of 257 or more bytes (`CFG_OUT_OF_RANGE`), or model matching a `forbidden_models` pattern (`CFG_FORBIDDEN_MODEL`) | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].forbidden_models` | string[] | Optional | `[]` | Optional array of deny patterns (case-insensitive glob matching; `[]` and arbitrary patterns are allowed, and no model names are hardcoded). At most 64 entries, each at most 256 bytes (bounds worst-case `O(pattern_len * model_len)` matching time) | Empty string element, invalid glob syntax, 65 or more entries, or entry of 257 or more bytes (`CFG_OUT_OF_RANGE`) | `REQ-WS-031` |
| `repositories[].heartbeat.inactivity_timeout_sec` | integer | Optional | `900` | `60..=7200` (default 15 minutes) | `<= 59` or `>= 7201` | `REQ-WS-017` |
| `repositories[].heartbeat.grace_period_sec` | integer | Optional | `120` | `0..=1800` (default 2 minutes) | Negative or `>= 1801` | `REQ-WS-017` |
| `repositories[].heartbeat.fast_fail_on_quota_429` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-016` |
| `repositories[].heartbeat.fast_fail_on_process_exit` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-016` |
| `repositories[].heartbeat.extend_on_worktree_process` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-015` |
| `repositories[].heartbeat.extend_on_heavy_queue` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-015` |
| `repositories[].retry.max_attempts` | integer | Optional | `3` | `1..=10` (`RetryLimit`) | `<= 0` or `>= 11` | `REQ-WS-024` |
| `repositories[].retry.backoff_secs` | integer[] | Optional | `[30, 120, 300]` | Length `>= max_attempts - 1` (minimum 1), each element in `1..=86400`, non-decreasing sequence. The `n`-th failure (`n < max_attempts`) uses `backoff_secs[n - 1]`, and the `max_attempts`-th failure immediately transitions to `Escalated` (with the default `max_attempts=3`, the 1st failure waits `30s`, the 2nd waits `120s`, and the 3rd escalates immediately; the trailing `300s` entry is used if `max_attempts` is raised) | Empty array, `len < max_attempts - 1`, element `<= 0`, or decreasing sequence | `REQ-WS-024` |
| `repositories[].stale_pr_threshold_sec` | integer | Optional | `3600` | `300..=86400` (default 1 hour) | `<= 299` or `>= 86401` | `REQ-WS-011` |
| `repositories[].issue_close_verify_grace_sec` | integer | Optional | `120` | `0..=3600` (default 2 minutes; grace period after PR merge to wait for all `linked_issues` to reflect `CLOSED` before emitting a missed-close notification, coordinated with periodic reconciliation `polling.interval_sec`) | Negative, `>= 3601`, or non-integer | `REQ-WS-037` |
| `repositories[].worktree.unpushed_diff_policy` | string | Optional | `"handover_or_escalate"` | `"handover_or_escalate"` \| `"escalate_only"` | String outside the enum | `REQ-WS-023` |
| `repositories[].worktree.child_worktree_prefix` | string | Optional | `"ws-steal"` | `[a-z0-9_-]{1,32}` | Path traversal (`..`, `/`) or empty string | `REQ-WS-021` |
| `repositories[].priority.bug_first_labels` | string[] | Optional | `["bug", "bug-first", "regression"]` | Array of non-empty strings (for multi-issue tasks, matching any single issue in `linked_issues` inherits `BugFirst`) | Empty element | `REQ-WS-011`, `REQ-WS-036` |
| `repositories[].priority.severity_labels` | string[] | Optional | `["severity:critical", "severity:high"]` | Array of non-empty strings | Empty element | `REQ-WS-011`, `REQ-WS-036` |
| `repositories[].priority.exclude_labels` | string[] | Optional | `["worksteal:exclude", "blocked:human"]` | Array of non-empty strings | Empty element | `REQ-WS-009` |
| `repositories[].escalation.target_bot` | string | Optional | Same as `lieutenant_bot` | Name of the destination Orca Bot. 1 to 64 characters, must not start with `-`, and must not contain whitespace or control characters (same rule as mail recipients; applies to the default `lieutenant_bot` value as well) | Empty string or format violation | `REQ-WS-024`, `REQ-WS-026`, `REQ-WS-037` |
| `repositories[].escalation.channel` | string | Optional | `"orca-mail"` | `"orca-mail"` \| `"stdout"` | String outside the enum | `REQ-WS-023`, `REQ-WS-026` |
| `repositories[].escalation.include_diff_summary` | boolean | Optional | `true` | `true` \| `false` | Non-boolean | `REQ-WS-023`, `REQ-WS-026` |

- For a repository with `escalation.channel: stdout`, notifications for unhandoverable unpushed diffs (SC-018) omit the original worktree path. The path appears only in the `orca-mail` body addressed to the `escalation.target_bot` recorded when the notification was generated. If `escalation.target_bot` or `escalation.channel` changes after generation, or if the repository is removed, the notification is held unsent and delivered once only if the original values are restored (it is never rerouted to a different recipient or channel). If Orca rejects the recipient (`ok:false`) or returns a malformed response (such as missing `ok`), the system retries every 300 seconds without consuming attempts; even if transient failures reach the cap (10 attempts), the notification is not abandoned and keeps retrying every 300 seconds until accepted once. If the default recipient (`lieutenant_bot`) is not a valid recipient name, the violation points to `repositories[].lieutenant_bot`.

### 2.8 `orca` (Orca Worker Launch)

The `orca` section is optional. When omitted, all defaults apply.

| Field Path | Type | Required | Default | Constraints | Rejection Conditions | Requirement |
| --- | --- | --- | --- | --- | --- | --- |
| `orca.start_gate_command` | string | Optional | None (no gate) | Non-empty command path (must be absolute on production daemon startup; a relative path fails with `CFG_FORBIDDEN_VALUE`, exit code `2`). When set, invoked per repository before issuing an epoch (before `schedule_next`); any non-zero exit code is treated as a denial | Empty string, embedded NUL byte, or non-string | `REQ-WS-001`, `REQ-WS-007` |
| `orca.caller_handle` | string | Optional (required on production daemon startup) | None | Caller handle passed to `orca orchestration --from`. 1 to 128 bytes of printable ASCII without whitespace, not starting with `-`. Omitting it is valid for `validate-config` and `--dry-run`, but production `daemon` startup fails with `CFG_MISSING_FIELD` (exit code `2`, before touching DB, socket, or ports) | Empty string, whitespace or control characters, leading `-`, 129 or more bytes, or non-string | `REQ-WS-001` |

---

## 3. Startup and Reload Error Specification

### 3.1 Startup (Fail-First)
- `worksteal` parses and validates `worksteal.yaml` at the very start of startup, before opening SQLite, binding the webhook port, or performing any Orca worker operation (`REQ-WS-031`).
- If one or more violations exist, `worksteal` writes structured errors to stderr and exits immediately with exit code `2` (configuration error):
  - Error code (for example, `CFG_UNKNOWN_FIELD`, `CFG_FORBIDDEN_MODEL`, `CFG_OUT_OF_RANGE`, `CFG_DUPLICATE_REPO`; full list in §3.3)
  - Violating field path (for example, `repositories[0].allowed_models[1]`)
  - Reason for the violation and expected constraint
- When multiple violations exist, `worksteal` reports as many as possible at once so the operator can fix them in a single pass.
- `worksteal daemon` emits one JSON line per violation: `{"event":"startup_failed","code":"CFG_*","path":"<field_path>"}` (including production-mode prerequisite violations such as `repositories[0].local_clone_path`). Configuration values and secrets are never printed.
- Production startup proceeds in this order: configuration validation -> `InstanceLock` -> SQLite (schema fingerprint) -> `orca run-current` -> comparison with `scheduler_meta.orca_run_id` in the DB -> hydrate and `WellFormed` -> listener bind. Only on the first startup when the DB has no recorded Run does the daemon automatically record the current Run. If the recorded Run differs from the current Run, regardless of whether incomplete launch deliveries (`SpawnWorker` or `ResumeWorker` in `in_flight` or `failed_retry`) exist, the daemon emits `{"event":"startup_failed","code":"orca_run_changed","pending_stops":<count>,"identified_stops":<count>,"remedy":"worker stops of the recorded run stay suspended while the service is stopped; stop the service (launchctl bootout), run worksteal acknowledge-orca-run --config <path>, then start it again (launchctl bootstrap)"}` and exits with code `3` (REV46-006, REV31-003; `remedy` is a fixed literal string with no paths or values). `pending_stops` is the count of unprocessed stops whose target must still be identified from the recorded Run's task list (`InterruptWorker` in `pending`, `in_flight`, or `failed_retry` with unknown dispatch). `identified_stops` is the count of unprocessed stops whose old-Run target has already been identified during acknowledgment (holding a dispatch and original Run). `worksteal doctor` reports the same two counts in its Fail message. The daemon does not overwrite the recorded Run or delivery rows, and never switches Runs merely because time elapsed.
- Effect stages (`daemon.effects` combined with `--observe` or `--dry-run`): `production` checks every production prerequisite and follows the order above. `observe` and `dry_run` use a planning core that writes nothing to the state DB: the DB is opened read-only, and when the DB file does not exist yet the daemon starts from the empty initial state, logs `{"event":"database_absent"}`, and creates no DB file (a dangling symlink at `storage.sqlite_path` or a non-empty `-wal` without its main file still fails with exit code `3`). Planning cores ingest observations (new tasks, pull request, label, and close observations, lease expiry) into memory, but assignment decisions (assignment, stealing, handover, and the escalation that accompanies a handover) are only emitted as `planned_operation` log lines and are never applied, so no task newly becomes `Assigned` and no lease or `epoch` is issued. A scheduling round plans at most one decision per repository, counting assignment and stealing together. Escalations reached by incorporated transitions (attempt-limit expiry or fast failure, restricted-action requests) are applied to memory, the issue-close grace period keeps `AwaitingIssueClose`, and the notifications these transitions produce for the responsible Orca Bot are only planned (`planned_operation`) and never sent. `planned_operation` is `info` when it contains domain events or outbox rows and differs from the previous plan of the same repository, and `debug` otherwise. State-changing control requests are rejected with `DryRun`. `dry_run` reads no external state, binds only the control socket, takes no host samples (it assumes zero host usage), and runs no periodic work. `observe` checks only the listener prerequisites (loopback `metrics.bind_addr` and an absolute `daemon.work_dir`; `orca.caller_handle` is neither required nor read), binds the control socket and `/metrics` but never the webhook listener (it would answer GitHub with 202 for deliveries it does not persist), and polls GitHub, samples host resources, and reads worker status with `orca orchestration worker-show --dispatch=<id> --full --json` only (no `--from`, no `run-current`). Its port set has no Orca write operation, no Git worktree operation, and no notifier at the type level. It rejects configuration reloads (`SIGHUP` and `reload`) and must be restarted to apply a new configuration. Observe mode is meant for a fresh installation (no DB) or for inspecting a stopped production DB. On a DB with history its plan can diverge from production: the planning core never confirms launches or reads past owners, a task with a prior owner is planned as a steal without inspecting the prior worktree (no Git port), an unfinished gated launch row keeps the gated pool from planning, and it does not follow a production daemon running against the same DB. Running observe mode next to a production daemon with the same configuration fails to bind `metrics.port`; use a separate configuration with another port. GitHub GraphQL rate limits are shared with any daemon that uses the same token or `gh` credentials.
- Recovery procedure after stopping with `orca_run_changed` (REV47-001, Issue #73):
  1. Stop the service: `launchctl bootout gui/<uid>/jp.ideo-plus.worksteal` (under launchd `KeepAlive`, exit code `3` restarts every `ThrottleInterval 30`, so stop the service first).
  2. Run `worksteal acknowledge-orca-run --config <path> [--json]`. If the production exclusive lock (`<work_dir>/worksteal.lock`) cannot be acquired (the daemon is running), exit `3` without touching the DB. If `orca run-current` fails or the DB does not exist, exit `3` without touching the DB. Configuration violations (including missing `orca.caller_handle`) exit `2`. Secret environment variables are not read.
  3. Using the last applied configuration, match delivery idempotency markers (`ws-idem:`) across all tasks in the old Run (for both incomplete launches and unprocessed stops with unknown dispatch). If a marker is not found in the Orca list, hold it as `Unconfirmed` and roll back all entries with exit code `3`. Only for targets externally verified as never started, explicitly confirm each entry one by one with `worksteal confirm-not-started --config <path> --key <idempotency-key> [--dry-run] [--json]` (records structured logs and SQLite audit logs, idempotent, no bulk wildcards allowed, `--dry-run` has zero side effects), then rerun `acknowledge-orca-run`. When a marker is found and the dispatch is identified, check whether `projection.liveness.verdict` in `worker-show --full` is `exited`: for stop targets, `exited` marks the stop complete, while a still-running worker preserves its dispatch and original Run for highest-priority stop upon restart (if even one entry remains unidentified, roll back all entries).
     If reconciliation stops on worktree verification, cross-check `git worktree list --porcelain` in the configured clone against `git rev-parse --show-toplevel --path-format=absolute --git-common-dir` in the target directory. Confirm there is exactly one candidate branch from the old generation, `git symbolic-ref HEAD` returns that branch, and the registered location and worktree admin directory resolve to the same physical path. Re-verify registration and physical identity even for saved paths. If another branch or another worktree occupies the same location, preserve its contents, restore the original branch and registration, and rerun acknowledgment.
     Only when every entry is reconciled, commit the Run update, delivery row updates, and per-entry audit events in a single SQLite transaction. Confirmed-exited launches are closed as `OrcaRunExited`, leaving any existing worktree for handover inspection. Launched workers that still need gate recording save their dispatch and keep the launch row open so restart retries only `record_start`. Even if the Run changes again before gate recording completes, this accepted delivery continues only that recording step.
     If a stop command (`worker-stop`) returns `stop_unknown` (exit unproven), the system does not automatically resend `worker-stop` and does not fall back to `worker-abandon`; it switches to exit-confirmation monitoring via `worker-show` and sends a single notification to the responsible Orca Bot.
  4. The command is idempotent across reruns. If the Run already matches, it writes nothing and exits `0` (0 targets). Any `failed_retry` rows that remain under a matching Run are same-Run retries and are not moved.
     If stdout was lost, read the affected targets back from the audit rows in the same DB (if the DB path is relative, resolve it against `daemon.work_dir`). Cross-check the Run ID, task, and epoch with this read-only query:

     ```sql
     SELECT json_extract(summary, '$.orca_run_id') AS acknowledged_run,
            repo_id, task_key, epoch, json_extract(summary, '$.effect_type') AS effect_type,
            json_extract(summary, '$.from') AS previous_status, json_extract(summary, '$.attempts') AS attempts
       FROM audit_events
      WHERE event_type = 'OrcaRunAcknowledged'
      ORDER BY id DESC;
     ```
     Run it with `sqlite3 -readonly <abs_db_path>`. Audit rows are available within `storage.retention_days`.

  5. After confirming success, restart the service with `launchctl bootstrap gui/<uid> <plist>`. Check the affected `repo`, `task_id`, and `epoch` from the command output or audit rows. If a task is `Assigned`, pause the pool with `worksteal pause --config <path> --repo <repo>` and report a protected-action request with `worksteal report-status --config <path> --repo <repo> --task <task_id> --epoch <epoch> --request-action force-push`. This executes no Git operation; it releases the lease and transitions the task to `Escalated`. Confirm `Queued` with `worksteal recover-task --config <path> --repo <repo> --task <task_id>` and resume with `worksteal resume --config <path> --repo <repo>`. If the task already entered `Cooldown` upon observing the old worker's exit at restart, wait for the cooldown to expire so it returns to `Queued`. The next assignment launches once under a new epoch and records the dispatch and worktree. If existing worktree inspection fails, preserve the diff and resolve the root cause.

### 3.2 Reload (`worksteal reload` / `SIGHUP`)
- A live reload reads the entire new configuration file and runs it through the exact same validation pipeline as startup (`REQ-WS-032`).
- Reload-specific invariant checks classify changes as follows:
  - **Hot-reloadable fields**: `daemon.log_level`, `daemon.tick_interval_sec`, `global_limits.*`, `polling.*`, and under `repositories[]`: `heartbeat.*`, `retry.*`, `stale_pr_threshold_sec`, `issue_close_verify_grace_sec`, `worktree.*`, `priority.*`, `escalation.*`, `allowed_agents`, `allowed_models`, `forbidden_models`, `max_workers` (when `new_max_workers >= current_busy_count`), adding a new repository, and removing a repository that has no `Busy` workers.
  - **Fields rejected on reload, requiring daemon restart (`CFG_RESTART_REQUIRED`)**: changes to `storage.sqlite_path`, `daemon.mode`, `daemon.work_dir`, `webhook.port`, and `metrics.port`. Changes to any field not listed as hot-reloadable (`daemon.log_format`, `daemon.effects`, remaining `storage.*`, remaining `webhook.*`, remaining `metrics.*`, `orca.start_gate_command`, `orca.caller_handle`, and existing repositories' `orca_repo_id`, `local_clone_path`, `lieutenant_bot`) are also conservatively treated as requiring a restart.
  - **Changes rejected against `Busy` count**: removing a repository with active `Busy` workers (`CFG_REPO_REMOVAL_BUSY`) and **shrinking `new_max_workers < current_busy_count`** (`CFG_SHRINK_BELOW_BUSY`). Reload always rejects these to protect the invariant `Busy <= max_workers` (`REQ-WS-006`) and state consistency.
  - Repositories are matched between old and new configs by `repo` (`owner/repo`). Reordering array entries alone produces no diff.
- In production mode, the daemon rebuilds external command adapters (label policy, notification routing, child worktree location, GitHub timeouts, `heavy_queue`, and registration of added repositories) from the new config first. Any config that violates the production prerequisites in §2.1, §2.7, or §2.8, or whose adapters cannot be built, is rejected before reaching the core (reported as `CFG_INCONSISTENT` or the applicable violation, leaving both config and adapters unchanged). The Orca caller handle and Run are inherited from startup (`run-current` is not called again).
- Only when validation succeeds does the daemon atomically swap in the new config and rebuilt adapters at a single event-loop transaction boundary (any deliveries emitted by that reload commit already use the new adapters). Rebuilding carries over GitHub `rateLimit` windows and cooldown deadlines, and preserves previously fetched start-gate display names (`orca repo list` is called only when repositories are added). The `reload` response returns right after the core commit without waiting for subsequent deliveries (however, `orca repo list` runs before commit, so a reload that adds repositories waits for that single call). The control socket `reload` response is `{"config_hash": …, "changed": [paths of hot-reloaded fields that changed]}` (values are omitted).
- If validation fails, the new config is discarded, the active config remains completely intact, and the daemon emits a structured error log, increments `worksteal_config_reload_failures_total`, and raises an operational alert.

### 3.3 Error Code Reference

Each error code maps 1-to-1 to `ConfigErrorCode` in `worksteal-runtime`. On startup, all of them exit with code `2`.

| Error Code | Stage | Trigger Condition |
| --- | --- | --- |
| `CFG_SYNTAX` | Pre-scan | YAML syntax error, non-UTF-8 input, empty document (including whitespace or comments only), multiple documents, non-mapping root, or non-scalar mapping key |
| `CFG_TOO_LARGE` | Pre-scan | Input exceeds 1 MiB (1,048,576 bytes) or node count exceeds 10,000 |
| `CFG_ALIAS_FORBIDDEN` | Pre-scan | Contains any anchor (`&a`) or alias (`*a`), rejecting Billion Laughs before expansion |
| `CFG_TAG_FORBIDDEN` | Pre-scan | Contains a YAML tag (`!!str`, `!foo`, etc.) |
| `CFG_DEPTH_EXCEEDED` | Pre-scan | Mapping or sequence nesting depth exceeds 32 |
| `CFG_DUPLICATE_KEY` | Pre-scan | Duplicate key within the same mapping (prevents silent last-write-wins; validation continues using the first occurrence) |
| `CFG_UNKNOWN_FIELD` | Typed validation | Key not defined in the schema (equivalent to `deny_unknown_fields`) |
| `CFG_MISSING_FIELD` | Typed validation | Missing required field or conditionally required field (`webhook.secret_env`, `polling.token_env`) |
| `CFG_TYPE_MISMATCH` | Typed validation | Type mismatch. Quoted scalars are always strings; unquoted `yes`, `on`, and `1` are not booleans, and `"10"` is not an integer. Unquoted YAML 1.2 Core Schema numbers (`-5`, `1e3`, `.inf`, `0x1F`, `0o17`, etc.), booleans, and nulls written in string fields (including enums) or string array elements are also type mismatches. Tokens in decimal fields that are not Core Schema numbers (such as `0.5e`) are type mismatches. Error messages never include the raw value (for example, `found a plain number`) |
| `CFG_OUT_OF_RANGE` | Typed validation | Numeric value out of range (including negatives and zero). Includes `schema_version != 1`, decimal `.nan`, `.inf`, and negative values, as well as `allowed_models` and `forbidden_models` exceeding 64 entries or 256 bytes per entry |
| `CFG_INVALID_ENUM` | Typed validation | String value outside the allowed enum |
| `CFG_INVALID_FORMAT` | Typed validation | Empty string or NUL byte, invalid `owner/repo` format, `orca_repo_id` containing whitespace, invalid environment variable name format, invalid `child_worktree_prefix` format, invalid `metrics.path` format, `local_clone_path` normalizing to empty, invalid IP address, fourth or further decimal digit (including trailing zero), scientific notation, or `0x`/`0o` notation |
| `CFG_FORBIDDEN_VALUE` | Typed validation | `storage.wal_mode: false`, `storage.sqlite_path: ":memory:"`, or non-loopback `webhook.bind_addr`. Additional checks on production daemon startup and reload: non-loopback `metrics.bind_addr`, or relative path in `daemon.work_dir`, `orca.start_gate_command`, or `repositories[].local_clone_path` |
| `CFG_EMPTY_COLLECTION` | Typed validation | Empty array for `repositories`, `allowed_agents`, `allowed_models`, or `retry.backoff_secs` |
| `CFG_INCONSISTENT` | Cross-field validation | `polling.timeout_sec >= interval_sec`, `backoff_max_sec < backoff_initial_sec`, decreasing or too-short `backoff_secs` (`< max_attempts - 1`), or both `webhook.enabled` and `polling.enabled` set to `false`. Additional checks on production daemon startup and reload: differing first `allowed_agents` element across repositories, or inability to construct production adapters on reload |
| `CFG_PORT_CONFLICT` | Cross-field validation | `webhook.port == metrics.port` (reported at path `metrics.port`) |
| `CFG_DUPLICATE_REPO` | Cross-field validation | Duplicate `repositories[].repo` (reported on the second and subsequent occurrences) |
| `CFG_DUPLICATE_ORCA_REPO_ID` | Cross-field validation | Duplicate `repositories[].orca_repo_id` |
| `CFG_DUPLICATE_CLONE_PATH` | Cross-field validation | Duplicate `local_clone_path` after lexical normalization (collapses repeated `/`, `.`, `..`, and trailing `/`, dropping `..` above root for absolute paths, without touching the filesystem) |
| `CFG_INVALID_GLOB` | Cross-field validation | Invalid glob syntax in `forbidden_models` (unclosed `[`, empty `[]` or `[!]`, trailing `\`, reversed range, or empty pattern) |
| `CFG_FORBIDDEN_MODEL` | Cross-field validation | `allowed_models[j]` matches any pattern in `forbidden_models` case-insensitively (reported at path `repositories[i].allowed_models[j]`) |
| `CFG_ENV_VAR_UNSET` | Cross-field validation | Environment variable referenced by a required `secret_env` or `token_env` is unset or empty |
| `CFG_RESTART_REQUIRED` | Reload | Change to a restart-required field listed in §3.2 |
| `CFG_REPO_REMOVAL_BUSY` | Reload | Removal of a repository that still has `Busy` workers |
| `CFG_SHRINK_BELOW_BUSY` | Reload | Shrinking `max_workers` below `current_busy_count` |
| `CFG_SOCKET_PATH_TOO_LONG` | Typed validation | Normalized `daemon.work_dir` plus the longer `/worksteal.dry-run.sock` exceeds 103 bytes (macOS `AF_UNIX` `sun_path` limit) |

For pre-scan violations other than `CFG_DUPLICATE_KEY`, scanning halts at the first violation and reports it alone without expanding or running later validation stages. Flow-style nesting deeper than 256 levels on a single line is rejected by the YAML scanner before depth counting and therefore reports `CFG_SYNTAX`.

If a section value is not a mapping (for example, `daemon: 5` or `repositories: [foo]`), only `CFG_TYPE_MISMATCH` is reported, without cascading `CFG_MISSING_FIELD` errors for child fields. A section with a null value (a bare `daemon:` line) is treated as omitted, whereas a null array element (`repositories: [~]`) reports `CFG_TYPE_MISMATCH`.

`config_hash` is the SHA-256 digest of all post-default fields encoded as length-prefixed `(field_path, normalized_value)` pairs in schema definition order (with arrays in written order). For secrets, only the environment variable name is hashed. IP addresses use `IpAddr` display format (`0:0:0:0:0:0:0:1` becomes `::1`), and `local_clone_path` is hashed with only repeated `/`, `.`, and trailing `/` collapsed (while keeping the raw written value), so these lexical variations change neither the hash nor reload diffs. Because collapsing `..` across symlinks can refer to a different physical target, `..` is not collapsed for comparison; diffs involving `..` conservatively trigger `CFG_RESTART_REQUIRED`. Only uniqueness checking (`CFG_DUPLICATE_CLONE_PATH`) collapses `..` and drops `..` above root. Key ordering, comments, and explicitly writing versus omitting default values do not change `config_hash`.

---

### 3.4 CLI (`worksteal-cli`) Configuration Subcommands and Exit Codes

- Exit codes: `0` success, `1` domain rejection (such as `StaleEpoch`), `2` configuration error, `3` runtime environment failure (daemon unreachable, timeout, protocol `v` mismatch, `Busy`, `DryRun`, or DB error), `64` usage error. `verify-epoch`, `report-complete`, and `report-status` treat every exit code other than `0` and `1` as rejection, and the pre-push hook blocks push on any non-zero exit code.
- Control socket resolution order: `--socket <path>` -> environment variable `WORKSTEAL_SOCKET` -> `daemon.work_dir` from `--config <path>` (`--config` reads only `daemon.work_dir` and `daemon.effects` without validating the whole file and resolves the socket of that stage: `worksteal.sock`, `worksteal.observe.sock`, or `worksteal.dry-run.sock`. `status --config <path> --observe` or `--dry-run` overrides the stage, which reaches a daemon whose stage was set only by the CLI flag. Unreadable config exits `2`, and if none is provided, exit `64`). The pre-push hook embeds `--socket`.
- `worksteal validate-config --config <path> [--json] [--production]`: runs the same validation pipeline as §3.1 and prints every violation as `<code> <path>: <reason>` (`--json` outputs `{"valid":false,"violations":[…]}`), exiting `2`. `--production` also checks production prerequisites (such as `orca.caller_handle`). Validation runs in two stages: stage 1 (base validation) reports all violations, and stage 2 (production prerequisites) is skipped if stage 1 has any violation (REV47-007). `doctor` follows the same two-stage order. Neither touches the DB, socket, or external commands during config validation.
- `worksteal doctor --config <path> [--json]`: checks config validation, absolute path resolution of external commands (`gh`, `orca`, `git`, `lsof`, `sysctl`, `heavy-queue`, `plutil`), `orca run-current`, `--from <handle>` and `--worktree path:<path>` in `orca orchestration worker-start --help` (host checks U-1, U-3), `orca_repo_id` in `orca repo list`, `lieutenant_bot` in `orca bot list` (and `escalation.target_bot` when using `orca-mail`), exit code and elapsed time of one `lsof` run (U-5; > 5 seconds is `warn`), socket path length, `0700` mode on `work_dir`, DB schema fingerprint (read-only), `orca_run_id` match (REV46-006), and on macOS `launchctl list jp.ideo-plus.worksteal` (intentional deviation from design §4.1 `launchctl print gui/<uid>/…` to avoid `unsafe` or extra dependencies for uid lookup; used only for `warn`). Each item reports `ok`, `warn`, or `fail`; any runtime `fail` exits `3`, while config-only violations exit `2`. External command output, paths, and environment variable values are never printed.
- `worksteal launchd-plist --config <path> --binary <abs path> --path <PATH>`: writes an XML-escaped plist matching the design template (`Label` `jp.ideo-plus.worksteal`, `KeepAlive.SuccessfulExit = false`, `ThrottleInterval 30`, `ExitTimeOut 330`, `Umask 63`, and environment variables `PATH` and `LANG` only) to stdout. Prepares `daemon.work_dir` and `<work_dir>/logs` with mode `0700` during generation. Verify generation succeeds before passing the plist to `launchctl bootstrap`. `--path` is required; missing or empty exits `64` (default system `PATH` cannot resolve `orca` or `gh`, preventing production daemon startup; REV47-012). Control characters (newline, NUL, U+0001..U+001F, etc.) in `--config`, `--binary`, or `--path` exit `64`, and in `daemon.work_dir` exit `2` (never emits invalid XML 1.0; REV47-003). Never writes `webhook.secret_env`, `polling.token_env` values, or `HOME` (secret delivery mechanism is open item N10).
- `worksteal acknowledge-orca-run --config <path> [--json]`: offline recovery after stopping with `orca_run_changed` (§3.1 procedure, REV47-001). Exits `0` on success (including 0 targets), `2` on config violation, `3` if the daemon is running, `orca run-current` fails, or the DB is invalid, and `64` on unknown or duplicate options, extra positional arguments, or missing `--config`.
- `worksteal events --config <path> [--since <id>] [--limit <n>] [--json]`: reads `audit_events` read-only without the daemon (same read-only open and schema-fingerprint check as `status --offline`; it can run while the daemon is running). Without `--since` it prints the last `--limit` rows (default `100`, at most `10000`) in ascending `id` order; with `--since <id>` it prints up to `--limit` rows after that `id`. Text output is one line per row (`id commit_seq occurred_at event_type repo task epoch summary`, `-` for absent values); `--json` prints one JSON object per row. When the DB has not been created yet it writes a note to stderr, prints nothing, and exits `0` without creating the DB. Exits `2` on config violation, `3` if the DB cannot be read or its schema does not match, and `64` on usage errors.
- Total subcommands: 20 (`daemon`; 13 socket subcommands: `enqueue`, `exclude`, `unexclude`, `reprioritize`, `complete-task`, `recover-task`, `pause`, `resume`, `reload`, `status`, `verify-epoch`, `report-complete`, `report-status`; plus `validate-config`, `doctor`, `launchd-plist`, `acknowledge-orca-run`, `confirm-not-started`, `events`).
- When the control socket is unreachable, the error message is `worksteal: daemon unreachable` with no socket path (intentional deviation from design §4.3 `(socket=<path>)` to avoid printing user home directories such as `/Users/…`; REV47-014).
- When opening an existing DB, the daemon first opens a read-only connection to inspect identity and schema fingerprint including any remaining WAL. The writable connection repeats the same check while suppressing checkpoint-on-close during inspection. This preserves both a mismatched DB file and its committed WAL and refuses startup even if the file is swapped after pre-inspection.
- Both read-only paths and normal startup reject with exit code `3` any pair where the main DB file is empty or missing while a non-empty `-wal` remains. When the main DB file is absent, the presence and length of `-wal` are checked before creating a new DB. If the configured path is a symlink, each relative link is resolved from its parent directory and the `-wal` matching the resolved target name is also checked; unresolvable links (such as cycles) fail inspection. Connections open with existing-file flags and verify the pair using the filename opened by SQLite before reading the first page. An empty file with no non-empty WAL can be initialized.
- Preservation covers stopped DB pairs and swaps occurring between pre-inspection and actual connection. If an external process truncates files or swaps one file after connection, consistency between file inspection and page reads cannot be guaranteed. Similarly, if another process creates a standalone WAL alongside new DB creation where neither existed, the two-file sequence is not atomic. Stop automatic service restarts and all other writers during recovery.
- If startup fails due to a schema mismatch, recover in this order:
  1. Stop the service, disable automatic restarts, and confirm no process holds the DB open.
  2. If the main DB file is empty or missing, archive that state and any remaining WAL (for symlinked paths, inspect the resolved target and its `-wal`), and locate a consistent backup containing the matching generation's main file. Never create an empty main file, delete the WAL, or mix generations. While stopped, back up the latest main DB file and any matching `-wal` together as a single point-in-time pair, and verify both byte-for-byte against the originals. Perform all further inspection on a copy in a separate directory.
  3. Prepare a build capable of reading both this schema and any unprocessed payloads. With a config pointing to the copy, verify the `database` check in `worksteal doctor --config <path>` and row reconstruction via `worksteal status --offline --config <path>`. Open the copy read-only and inspect unprocessed stop commands and notification idempotency keys, statuses, and payloads in `outbox_entries`, along with per-epoch workers, dispatches, and worktrees in `worker_dispatches`.
  4. Resume the service using the verified build and the latest consistent pair. Keep the service stopped and the archived originals intact until verification completes.
- Read-only paths (`status --offline`, `doctor`, `events`, `daemon --dry-run`, `daemon --observe`) open the DB with `SQLITE_OPEN_READ_ONLY` and never modify the main DB bytes or table rows. Note that opening a WAL-mode DB after the daemon has stopped (when `-wal` and `-shm` were cleaned up) causes SQLite to create an empty `-wal` and shared-memory index `-shm` for reading, which may remain after closing (REV47-002). `immutable=1` is not used because it could conflict with and corrupt a running daemon. SC-026 verifies that the main DB bytes do not change and `-wal` contains zero frames. When the DB does not exist yet, `status --offline` reports the empty initial state with `"database": "absent"` (`database: absent (not created yet)` in text) and exits `0` without creating anything. `status --offline` and `--dry-run` validate the schema fingerprint just like `doctor` and reject mismatched DBs with exit code `3` (REV47-013).

## 4. Required PBT Test Classes

The `worksteal-runtime` configuration parser enforces property-based testing (PBT) across all test classes below as a mandatory CI gate (`REQ-WS-029`, `REQ-WS-031`, `REQ-WS-032`).

| Test Class | Test Input Pattern | Expected Invariant |
| --- | --- | --- |
| Malformed YAML | Unclosed quotes, bad indentation, binary garbage, empty files, oversized files (> 1 MiB) | Never panics and always returns `Err`. Malformed syntax returns `CFG_SYNTAX`; oversized files return `CFG_TOO_LARGE` before parsing (bounded file reading itself is the stage 3c loader's responsibility) |
| Anchor Bomb (Billion Laughs) | Recursive or exponentially expanding YAML aliases/anchors | Never exhausts memory or hangs; rejects immediately with `CFG_ALIAS_FORBIDDEN` on the first anchor, or `CFG_DEPTH_EXCEEDED` / `CFG_TOO_LARGE` on depth or node limits |
| Unknown Key Injection | Random unknown keys at root, inside any section, or inside `repositories[]` | Always rejected with `CFG_UNKNOWN_FIELD` via `deny_unknown_fields` |
| Type Mismatch | String, boolean, or array in an integer field; `"yes"` or `1` in a boolean field | No implicit coercion; rejected as a type error |
| Negative, Zero, or Out-of-Range | `max_workers=0`, `inactivity_timeout_sec=-1`, `max_kern_num_files_ratio=0.0 / 1.2 / NaN / Inf` | Rejected as a range constraint violation |
| Inverted Bounds | `polling.timeout_sec >= polling.interval_sec`, `backoff_max_sec < backoff_initial_sec`, non-monotonic `backoff_secs` | Rejected as a logical consistency error |
| Forbidden Model Intersection | Model names matching any `forbidden_models` pattern (such as `["*high*", "*xhigh*"]`, including mixed case) placed in `allowed_models` | Always rejected with `CFG_FORBIDDEN_MODEL` (never rejected when `forbidden_models: []`) |
| Invalid Bind Address | `webhook.bind_addr: "0.0.0.0"` (non-loopback), `metrics.bind_addr: "not-an-ip"` (invalid IP) | Rejected as a loopback violation for `webhook.bind_addr` and an invalid IP for `metrics.bind_addr` (valid LAN IPs and `"0.0.0.0"` are allowed in `metrics.bind_addr`) |
| Duplicate Repo, Duplicate Path, or Port Conflict | Duplicate `owner/repo`, duplicate `orca_repo_id`, duplicate `local_clone_path`, or `webhook.port == metrics.port` | Rejected as a uniqueness violation |
| Empty Array, Empty Backoff, or Short Backoff | `repositories: []`, `allowed_models: []`, `retry.backoff_secs: []`, `backoff_secs.len() < max_attempts - 1` | Rejected as an empty-collection or insufficient-length violation |
| Reload Atomicity and Busy-Shrink Rejection | Running `reload` against a live valid config with random invalid YAML, restart-required field changes, or `new_max_workers < current_busy_count` | Not a single bit of the active config's hash or parameters changes |

---

## 5. `worksteal.yaml` Examples

### 5.1 Full Configuration Example (Managing Two Repositories: `fraktor-rs` and `worksteal`)

The example below manages `j5ik2o/fraktor-rs` and `ideo-plus/worksteal` from a single daemon. Replace paths and UUIDs with environment-specific values, and inject secrets through environment variables.

```yaml
schema_version: 1

daemon:
  mode: launchd
  work_dir: /var/lib/worksteal
  log_level: info
  log_format: json
  effects: production
  tick_interval_sec: 10

global_limits:
  max_kern_num_files_ratio: 0.50
  max_concurrent_lean_builds: 1
  max_concurrent_apalache_runs: 1
  heavy_queue:
    enabled: true
    binary_path: heavy-queue
    status_timeout_sec: 5

storage:
  sqlite_path: /var/lib/worksteal/state.sqlite3
  wal_mode: true
  busy_timeout_ms: 5000
  retention_days: 30
  webhook_dedup_ttl_sec: 86400
  snapshot_interval_sec: 300

webhook:
  enabled: true
  bind_addr: 127.0.0.1
  port: 18765
  secret_env: WORKSTEAL_WEBHOOK_SECRET
  max_body_bytes: 1048576
  orca_forward_source: orca-github-events

polling:
  enabled: true
  interval_sec: 60
  timeout_sec: 30
  backoff_initial_sec: 15
  backoff_max_sec: 600
  auth_source: gh_cli

metrics:
  enabled: true
  bind_addr: 127.0.0.1
  port: 19108
  path: /metrics

repositories:
  - repo: ideo-plus/worksteal
    orca_repo_id: 00000000-0000-4000-8000-000000000001
    local_clone_path: /srv/repos/ideo-plus/worksteal
    lieutenant_bot: worksteal-lieutenant
    max_workers: 2
    allowed_agents:
      - antigravity
    allowed_models:
      - gemini-4-neon-medium
      - gemini-4-neon-low
    forbidden_models:
      - "*high*"
      - "*xhigh*"
    heartbeat:
      inactivity_timeout_sec: 900
      grace_period_sec: 120
      fast_fail_on_quota_429: true
      fast_fail_on_process_exit: true
      extend_on_worktree_process: true
      extend_on_heavy_queue: true
    retry:
      max_attempts: 3
      backoff_secs: [30, 120, 300]
    stale_pr_threshold_sec: 3600
    issue_close_verify_grace_sec: 120
    worktree:
      unpushed_diff_policy: handover_or_escalate
      child_worktree_prefix: ws-steal
    priority:
      bug_first_labels:
        - bug
        - bug-first
        - regression
      severity_labels:
        - severity:critical
        - severity:high
      exclude_labels:
        - worksteal:exclude
        - blocked:human
    escalation:
      target_bot: worksteal-lieutenant
      channel: orca-mail
      include_diff_summary: true

  - repo: j5ik2o/fraktor-rs
    orca_repo_id: 00000000-0000-4000-8000-000000000002
    local_clone_path: /srv/repos/j5ik2o/fraktor-rs
    lieutenant_bot: fraktor-lieutenant
    max_workers: 3
    allowed_agents:
      - antigravity
    allowed_models:
      - gemini-4-neon-medium
      - gemini-4-neon-low
    forbidden_models:
      - "*high*"
      - "*xhigh*"
    heartbeat:
      inactivity_timeout_sec: 900
      grace_period_sec: 120
      fast_fail_on_quota_429: true
      fast_fail_on_process_exit: true
      extend_on_worktree_process: true
      extend_on_heavy_queue: true
    retry:
      max_attempts: 3
      backoff_secs: [30, 120, 300]
    stale_pr_threshold_sec: 3600
    issue_close_verify_grace_sec: 120
    worktree:
      unpushed_diff_policy: handover_or_escalate
      child_worktree_prefix: frk-steal
    priority:
      bug_first_labels:
        - bug
        - bug-first
        - regression
      severity_labels:
        - severity:critical
        - severity:high
      exclude_labels:
        - worksteal:exclude
        - blocked:human
    escalation:
      target_bot: fraktor-lieutenant
      channel: orca-mail
      include_diff_summary: true
```

### 5.2 Minimal Single-Repository Configuration Example

The minimal configuration below relies on defaults wherever possible.

```yaml
schema_version: 1

daemon:
  work_dir: /var/lib/worksteal

storage:
  sqlite_path: /var/lib/worksteal/state.sqlite3

webhook:
  secret_env: WORKSTEAL_WEBHOOK_SECRET

repositories:
  - repo: ideo-plus/worksteal
    orca_repo_id: 00000000-0000-4000-8000-000000000001
    local_clone_path: /srv/repos/ideo-plus/worksteal
    lieutenant_bot: worksteal-lieutenant
    max_workers: 2
    allowed_agents:
      - antigravity
    allowed_models:
      - gemini-4-neon-medium
```
