//! SQLite スキーマ（起動時に初期化する。未リリースのためマイグレーションはない）。

/// `PRAGMA application_id`（`'WST1'`）。
pub(crate) const APPLICATION_ID: i64 = 0x5753_5431;
/// `PRAGMA user_version`。`2` で `worker_dispatches` の `dispatch_id` を NULL 可にし `worktree_path` を足した。
/// `3` で `scheduler_meta.orca_run_id`（配送を任せた Orca の Run。REV46-006）を足した
/// （それより前の DB は `ForeignDatabase` で起動時に拒否する。未リリースのためマイグレーションはない）。
/// `4` で取得元付きの受信印と配送ごとの再取得義務を永続化する。
/// `7` で各対象の受領時所有者とPR証拠の適用先を保存する。
/// `8` で配送の保留中に所有者が交代したIssueを保存する。
pub(crate) const USER_VERSION: i64 = 8;

/// 全表・索引・トリガの定義。`WellFormed` の条件の一部（Issue 排他・PR 一意・`next_epoch` 単調・
/// リース世代 < `next_epoch`・プール横断の `worker_key` 一意）を DB 制約でも多重に守る。
pub(crate) const SCHEMA_DDL: &str = r"
CREATE TABLE scheduler_meta (
  id            INTEGER PRIMARY KEY CHECK (id = 1),
  next_epoch    INTEGER NOT NULL CHECK (next_epoch >= 1),
  global_paused INTEGER NOT NULL CHECK (global_paused IN (0, 1)),
  config_hash   TEXT    NOT NULL,
  commit_seq    INTEGER NOT NULL CHECK (commit_seq >= 0),
  orca_run_id   TEXT    CHECK (orca_run_id IS NULL OR length(orca_run_id) BETWEEN 1 AND 128)
) STRICT;
CREATE TRIGGER scheduler_meta_epoch_monotonic BEFORE UPDATE OF next_epoch ON scheduler_meta
  WHEN NEW.next_epoch < OLD.next_epoch BEGIN SELECT RAISE(ABORT, 'next_epoch regression'); END;

CREATE TABLE repo_state (
  repo_id      TEXT    PRIMARY KEY,
  repo_key     INTEGER NOT NULL UNIQUE CHECK (repo_key BETWEEN 1 AND 4294967295),
  max_workers  INTEGER NOT NULL CHECK (max_workers BETWEEN 1 AND 64),
  paused       INTEGER NOT NULL CHECK (paused IN (0, 1)),
  last_sync_at INTEGER
) STRICT;

CREATE TABLE worker_slots (
  repo_id      TEXT    NOT NULL REFERENCES repo_state(repo_id),
  worker_id    TEXT    NOT NULL CHECK (length(worker_id) BETWEEN 1 AND 128),
  worker_key   INTEGER NOT NULL UNIQUE CHECK (worker_key BETWEEN 1 AND 4294967295),
  slot_order   INTEGER NOT NULL CHECK (slot_order >= 0),
  state        TEXT    NOT NULL CHECK (state IN ('Idle', 'Busy', 'Draining', 'Faulted')),
  current_task TEXT    CHECK (current_task IS NULL OR length(current_task) = 26),
  PRIMARY KEY (repo_id, worker_id),
  UNIQUE (repo_id, slot_order)
) STRICT;

CREATE TABLE tasks (
  repo_id                    TEXT    NOT NULL REFERENCES repo_state(repo_id),
  task_key                   TEXT    NOT NULL CHECK (length(task_key) = 26 AND task_key GLOB '[0-7]*'),
  task_order                 INTEGER NOT NULL CHECK (task_order >= 0),
  parent_issue               INTEGER CHECK (parent_issue IS NULL OR parent_issue >= 1),
  state                      TEXT    NOT NULL CHECK (state IN ('Blocked', 'Queued', 'Assigned', 'InMergeQueue',
                                                     'AwaitingIssueClose', 'Cooldown', 'Completed', 'Escalated')),
  priority_tier              INTEGER NOT NULL CHECK (priority_tier BETWEEN 0 AND 3),
  override_priority          INTEGER CHECK (override_priority IS NULL OR override_priority BETWEEN 0 AND 3),
  excluded_locally           INTEGER NOT NULL CHECK (excluded_locally IN (0, 1)),
  excluded_by_label          INTEGER NOT NULL CHECK (excluded_by_label IN (0, 1)),
  pr_number                  INTEGER CHECK (pr_number IS NULL OR pr_number >= 1),
  pr_updated_at              INTEGER,
  pr_merged_at               INTEGER,
  unclosed_issue_notified    INTEGER NOT NULL DEFAULT 0 CHECK (unclosed_issue_notified IN (0, 1)),
  attempts                   INTEGER NOT NULL CHECK (attempts BETWEEN 0 AND 255),
  next_retry_at              INTEGER,
  last_webhook_observed_at   INTEGER,
  last_github_updated_at     INTEGER,
  last_observed_github_state TEXT    CHECK (last_observed_github_state IS NULL OR last_observed_github_state IN
                               ('Open', 'InMergeQueue', 'Merged', 'Ejected:CiFailed', 'Ejected:MergeConflict',
                                'Ejected:Timeout', 'Ejected:RemovedByUser', 'Ejected:Unknown')),
  PRIMARY KEY (repo_id, task_key),
  UNIQUE (repo_id, task_order)
) STRICT;
CREATE UNIQUE INDEX tasks_active_pr ON tasks(repo_id, pr_number)
  WHERE pr_number IS NOT NULL AND state != 'Completed';

CREATE TABLE task_issues (
  repo_id      TEXT    NOT NULL,
  task_key     TEXT    NOT NULL CHECK (length(task_key) = 26),
  issue_number INTEGER NOT NULL CHECK (issue_number >= 1),
  is_active    INTEGER NOT NULL CHECK (is_active IN (0, 1)),
  PRIMARY KEY (repo_id, task_key, issue_number),
  FOREIGN KEY (repo_id, task_key) REFERENCES tasks(repo_id, task_key) ON DELETE CASCADE
) STRICT;
CREATE UNIQUE INDEX task_issues_active ON task_issues(repo_id, issue_number) WHERE is_active = 1;
CREATE TRIGGER tasks_sync_issue_activity AFTER UPDATE OF state ON tasks BEGIN
  UPDATE task_issues SET is_active = (NEW.state != 'Completed')
   WHERE repo_id = NEW.repo_id AND task_key = NEW.task_key;
END;
CREATE TRIGGER task_issues_activity_consistent BEFORE INSERT ON task_issues
  WHEN NEW.is_active IS NOT (SELECT state != 'Completed' FROM tasks
                              WHERE repo_id = NEW.repo_id AND task_key = NEW.task_key)
  BEGIN SELECT RAISE(ABORT, 'task_issues.is_active mismatch'); END;
CREATE TRIGGER task_issues_activity_consistent_on_update BEFORE UPDATE OF repo_id, task_key, is_active ON task_issues
  WHEN NEW.is_active IS NOT (SELECT state != 'Completed' FROM tasks
                              WHERE repo_id = NEW.repo_id AND task_key = NEW.task_key)
  BEGIN SELECT RAISE(ABORT, 'task_issues.is_active mismatch'); END;

CREATE TABLE task_blockers (
  repo_id      TEXT    NOT NULL,
  task_key     TEXT    NOT NULL,
  issue_number INTEGER NOT NULL CHECK (issue_number >= 1),
  PRIMARY KEY (repo_id, task_key, issue_number),
  FOREIGN KEY (repo_id, task_key) REFERENCES tasks(repo_id, task_key) ON DELETE CASCADE
) STRICT;

CREATE TABLE leases (
  repo_id               TEXT    NOT NULL,
  task_key              TEXT    NOT NULL CHECK (length(task_key) = 26),
  worker_id             TEXT    NOT NULL,
  epoch                 INTEGER NOT NULL UNIQUE CHECK (epoch >= 1),
  effective_activity_at INTEGER NOT NULL,
  grace_deadline        INTEGER,
  worktree_path         TEXT,
  PRIMARY KEY (repo_id, task_key),
  UNIQUE (repo_id, worker_id),
  FOREIGN KEY (repo_id, task_key)  REFERENCES tasks(repo_id, task_key),
  FOREIGN KEY (repo_id, worker_id) REFERENCES worker_slots(repo_id, worker_id)
) STRICT;
CREATE TRIGGER leases_epoch_below_next BEFORE INSERT ON leases
  WHEN NEW.epoch >= (SELECT next_epoch FROM scheduler_meta WHERE id = 1)
  BEGIN SELECT RAISE(ABORT, 'lease epoch must be < next_epoch'); END;
CREATE TRIGGER leases_epoch_below_next_on_update BEFORE UPDATE OF epoch ON leases
  WHEN NEW.epoch >= (SELECT next_epoch FROM scheduler_meta WHERE id = 1)
  BEGIN SELECT RAISE(ABORT, 'lease epoch must be < next_epoch'); END;

CREATE TABLE local_deques (
  repo_id   TEXT    NOT NULL,
  worker_id TEXT    NOT NULL,
  seq       INTEGER NOT NULL CHECK (seq >= 0),
  task_key  TEXT    NOT NULL CHECK (length(task_key) = 26),
  PRIMARY KEY (repo_id, worker_id, seq),
  UNIQUE (repo_id, task_key),
  FOREIGN KEY (repo_id, worker_id) REFERENCES worker_slots(repo_id, worker_id)
) STRICT;

CREATE TABLE global_queue_entries (
  repo_id  TEXT    NOT NULL REFERENCES repo_state(repo_id),
  seq      INTEGER NOT NULL CHECK (seq >= 0),
  task_key TEXT    NOT NULL CHECK (length(task_key) = 26),
  PRIMARY KEY (repo_id, seq),
  UNIQUE (repo_id, task_key)
) STRICT;

CREATE TABLE worker_dispatches (
  repo_id     TEXT    NOT NULL,
  worker_id   TEXT    NOT NULL,
  epoch       INTEGER NOT NULL,
  task_key    TEXT    NOT NULL CHECK (length(task_key) = 26),
  dispatch_id   TEXT,
  worktree_path TEXT,
  request_id    TEXT,
  started_at    INTEGER NOT NULL,
  PRIMARY KEY (repo_id, worker_id, epoch)
) STRICT;
CREATE INDEX worker_dispatches_task ON worker_dispatches(repo_id, task_key, epoch);

CREATE TABLE handover_plans (
  repo_id        TEXT    NOT NULL,
  task_key       TEXT    NOT NULL CHECK (length(task_key) = 26),
  worktree_path  TEXT    NOT NULL,
  worktree_state TEXT    NOT NULL CHECK (worktree_state IN
                   ('HasExistingPr', 'NoPrWithPushedBranch', 'NoPrWithUnpushedLocalDiff', 'NoPrClean')),
  pr_number      INTEGER,
  safe4          INTEGER NOT NULL CHECK (safe4 IN (0, 1)),
  decision       TEXT    NOT NULL CHECK (decision IN
                   ('NewChildWorktreeFromPr', 'NewChildWorktreeFromPushedBranch', 'HandoverExistingWorktree',
                    'NewChildWorktreeFromBase', 'EscalatePreservingDiff')),
  inspected_at   INTEGER NOT NULL,
  PRIMARY KEY (repo_id, task_key)
) STRICT;

CREATE TABLE outbox_entries (
  idempotency_key TEXT    PRIMARY KEY,
  commit_seq      INTEGER NOT NULL,
  effect_index    INTEGER NOT NULL,
  repo_id         TEXT,
  task_key        TEXT    CHECK (task_key IS NULL OR length(task_key) = 26),
  epoch           INTEGER,
  effect_type     TEXT    NOT NULL CHECK (effect_type IN
                    ('SpawnWorker', 'ResumeWorker', 'InterruptWorker', 'NotifyLieutenant')),
  payload_json    TEXT    NOT NULL,
  status          TEXT    NOT NULL CHECK (status IN
                    ('pending', 'in_flight', 'delivered', 'failed_retry', 'dead_letter', 'superseded')),
  attempt         INTEGER NOT NULL CHECK (attempt >= 0),
  next_at         INTEGER,
  last_error_code TEXT,
  created_at      INTEGER NOT NULL,
  UNIQUE (commit_seq, effect_index)
) STRICT;
CREATE INDEX outbox_entries_owner ON outbox_entries(repo_id, task_key, epoch);
CREATE INDEX outbox_entries_open ON outbox_entries(status, commit_seq, effect_index)
  WHERE status IN ('pending', 'in_flight', 'failed_retry');

CREATE TABLE webhook_dedup (
  delivery_id  TEXT    PRIMARY KEY,
  received_at  INTEGER NOT NULL,
  payload_hash TEXT    NOT NULL
) STRICT;

CREATE TABLE issue_observations (
  repo TEXT NOT NULL, number INTEGER NOT NULL CHECK(number > 0), task TEXT,
  closed INTEGER NOT NULL CHECK(closed IN (0,1)), updated_at INTEGER NOT NULL CHECK(updated_at >= 0),
  fetch_started_at INTEGER NOT NULL CHECK(fetch_started_at >= 0), PRIMARY KEY(repo,number)
) STRICT;
CREATE TABLE webhook_refetch (
  delivery_id TEXT PRIMARY KEY REFERENCES webhook_dedup(delivery_id),
  generation INTEGER NOT NULL CHECK (generation > 0),
  received_seq INTEGER NOT NULL CHECK (received_seq > 0 AND received_seq <= generation),
  required_at INTEGER NOT NULL,
  repo TEXT NOT NULL,
  task TEXT,
  pr INTEGER,
  issues TEXT NOT NULL,
  covered_issues TEXT NOT NULL,
  covered_pr_task TEXT,
  issue_required_at TEXT NOT NULL,
  issue_owners TEXT NOT NULL,
  reassigned_issues TEXT NOT NULL
) STRICT;

CREATE TABLE audit_events (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  commit_seq  INTEGER NOT NULL,
  occurred_at INTEGER NOT NULL,
  repo_id     TEXT,
  task_key    TEXT    CHECK (task_key IS NULL OR length(task_key) = 26),
  epoch       INTEGER,
  event_type  TEXT    NOT NULL,
  summary     TEXT    NOT NULL
) STRICT;
";
