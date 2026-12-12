//! Shell 結合試験の共通部品：一時ディレクトリの設定ファイルと SQLite、決定論フェイク、同期ドライバ。

use std::path::{Path, PathBuf};

use tempfile::TempDir;
use worksteal_domain::{
  FencingEpoch, GlobalHostBudget, IssueNumber, Permille, PriorityTier, Task, TaskKey, TaskState, TimestampSecs,
};
use worksteal_runtime::{
  ControlInput, ControlReply, DriveReport, EnvSnapshot, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier,
  FakeOrca, HostBudgetSample, PortBundle, RepoId, RuntimeCore, RuntimeEnvelope, RuntimeInput, SqliteStore,
  StartupOutcome, SyncDriver, TaskControl, TaskUlid, TimerInput, WorktreePath,
};

pub const SECRET_ENV: &str = "WORKSTEAL_WEBHOOK_SECRET";
pub const GATE_COMMAND: &str = "/usr/local/bin/claude-start-gate";

/// 設定ファイルに書く 1 リポジトリ。
#[derive(Debug, Clone, Copy)]
pub struct RepoSpec {
  pub name: &'static str,
  pub max_workers: u16,
  pub agents: &'static str,
}

impl RepoSpec {
  pub const fn new(name: &'static str, max_workers: u16) -> Self {
    Self { name, max_workers, agents: "antigravity" }
  }

  pub const fn claude(name: &'static str, max_workers: u16) -> Self {
    Self { name, max_workers, agents: "claude" }
  }
}

/// 妥当な設定の YAML。`gate` なら `orca.start_gate_command` を設定する。
pub fn config_yaml(db: &Path, repos: &[RepoSpec], gate: bool) -> String {
  let mut out = format!(
    "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\nstorage:\n  sqlite_path: {}\nwebhook:\n  secret_env: {SECRET_ENV}\n",
    db.display()
  );
  if gate {
    out.push_str(&format!("orca:\n  start_gate_command: {GATE_COMMAND}\n"));
  }
  out.push_str("repositories:\n");
  for (index, spec) in repos.iter().enumerate() {
    out.push_str(&format!(
      "  - repo: {}\n    orca_repo_id: 00000000-0000-4000-8000-{index:012}\n    local_clone_path: /srv/repos/r{index}\n    \
       lieutenant_bot: lieutenant\n    max_workers: {}\n    allowed_agents: [{}]\n    allowed_models: [gemini-4-neon-medium]\n    \
       forbidden_models: [\"*high*\", \"*xhigh*\"]\n",
      spec.name, spec.max_workers, spec.agents
    ));
  }
  out
}

pub fn env() -> EnvSnapshot {
  EnvSnapshot::from_names([SECRET_ENV])
}

pub fn healthy_budget() -> GlobalHostBudget {
  GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(100).expect("permille"),
    max_kern_num_files_permille: Permille::new(900).expect("permille"),
    active_lean_builds: 0,
    max_lean_builds: 1,
    active_apalache_runs: 0,
    max_apalache_runs: 1,
  }
}

pub fn repo(name: &str) -> RepoId {
  RepoId::parse(name).expect("repo id")
}

pub fn issue(n: u64) -> IssueNumber {
  IssueNumber::new(n).expect("issue")
}

/// 一時ディレクトリの設定ファイルと DB、フェイク一式、核。
pub struct World {
  pub dir: TempDir,
  pub core: Option<RuntimeCore<SqliteStore>>,
  pub github: FakeGitHub,
  pub orca: FakeOrca,
  pub git: FakeGitWorktree,
  pub host: FakeHostBudget,
  pub notifier: FakeNotifier,
  pub now: u64,
}

impl World {
  /// 設定を書き、起動経路で核を組み、`Restarted` を流す。
  pub fn start(repos: &[RepoSpec], gate: bool) -> Self {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("state").join("worksteal.db");
    std::fs::write(dir.path().join("worksteal.yaml"), config_yaml(&db, repos, gate)).expect("write config");
    let root = WorktreePath::parse(&dir.path().join("worktrees")).expect("worktree root");
    let sample = HostBudgetSample {
      kern_num_files_ratio: Permille::new(100).expect("permille"),
      active_lean_builds: 0,
      active_apalache_runs: 0,
    };
    let mut world = Self {
      dir,
      core: None,
      github: FakeGitHub::new(),
      orca: FakeOrca::new(),
      git: FakeGitWorktree::new(root),
      host: FakeHostBudget::new(sample),
      notifier: FakeNotifier::new(),
      now: 1_000_000,
    };
    world.boot();
    world
  }

  pub fn config_path(&self) -> PathBuf {
    self.dir.path().join("worksteal.yaml")
  }

  pub fn db_path(&self) -> PathBuf {
    self.dir.path().join("state").join("worksteal.db")
  }

  /// 同じ設定ファイルと DB から起動し直す（フェイクは引き継ぐ）。
  pub fn boot(&mut self) {
    self.core = None;
    let core = StartupOutcome::boot(&self.config_path(), &env(), healthy_budget()).expect("boot");
    self.core = Some(core);
    let report = self.drive(RuntimeInput::Restarted);
    assert!(report.fatal.is_none(), "restart failed: {:?}", report.fatal);
  }

  pub fn core(&self) -> &RuntimeCore<SqliteStore> {
    self.core.as_ref().expect("core")
  }

  pub fn drive(&mut self, input: RuntimeInput) -> DriveReport {
    let driver = SyncDriver::new(self.config_path(), env());
    let mut ports = PortBundle {
      github: &mut self.github,
      orca: &mut self.orca,
      git: &mut self.git,
      host: &mut self.host,
      notifier: &mut self.notifier,
    };
    let core = self.core.as_mut().expect("core");
    driver.drive(core, &mut ports, RuntimeEnvelope { now: TimestampSecs::new(self.now), input })
  }

  pub fn advance(&mut self, secs: u64) {
    self.now += secs;
  }

  pub fn timer(&mut self, timer: TimerInput) -> DriveReport {
    self.drive(RuntimeInput::Timer(timer))
  }

  pub fn control(&mut self, control: ControlInput) -> DriveReport {
    self.drive(RuntimeInput::Control(control))
  }

  pub fn enqueue(&mut self, name: &str, issues: &[u64]) -> TaskUlid {
    let control = TaskControl::Enqueue {
      repo: repo(name),
      linked_issues: issues.iter().map(|n| issue(*n)).collect(),
      parent_issue: None,
      blocked_by_issues: Vec::new(),
      priority: PriorityTier::Normal,
    };
    let report = self.control(ControlInput::Task(control));
    match report.replies.as_slice() {
      | [ControlReply::Enqueued(task)] => task.clone(),
      | other => panic!("enqueue failed: {other:?}"),
    }
  }

  pub fn task(&self, name: &str, task: &TaskUlid) -> Task {
    let key: TaskKey = task.to_key();
    let view = self.core().view();
    let repo_key = view.interns().repo_key(&repo(name)).expect("repo key");
    let index = view.scheduler().find_pool_index(repo_key).expect("pool");
    view.scheduler().pools[index].tasks.iter().find(|t| t.key == key).expect("task").clone()
  }

  pub fn state(&self, name: &str, task: &TaskUlid) -> TaskState {
    self.task(name, task).state
  }

  pub fn lease_epoch(&self, name: &str, task: &TaskUlid) -> Option<FencingEpoch> {
    self.task(name, task).active_lease.map(|lease| lease.epoch)
  }

  /// タスクのリースを持つワーカー。
  pub fn task_worker(&self, name: &str, task: &TaskUlid) -> worksteal_runtime::WorkerId {
    let lease = self.task(name, task).active_lease.expect("leased task");
    self.core().view().interns().worker_id(lease.worker_key).expect("worker id").clone()
  }

  pub fn next_epoch(&self) -> u64 {
    self.core().view().scheduler().next_epoch.get()
  }

  pub fn raw(&self) -> rusqlite::Connection {
    rusqlite::Connection::open(self.db_path()).expect("raw connection")
  }

  /// `outbox_entries` の `(key, effect_type, status, attempt)`（確定順）。
  pub fn outbox(&self) -> Vec<(String, String, String, i64)> {
    let db = self.raw();
    let mut statement = db
      .prepare(
        "SELECT idempotency_key, effect_type, status, attempt FROM outbox_entries ORDER BY commit_seq, effect_index",
      )
      .expect("outbox query");
    statement
      .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
      .expect("rows")
      .collect::<Result<_, _>>()
      .expect("collect")
  }

  pub fn outbox_status(&self, key_prefix: &str) -> Vec<String> {
    self.outbox().into_iter().filter(|(key, ..)| key.starts_with(key_prefix)).map(|(_, _, status, _)| status).collect()
  }

  /// ドメインの表を `SELECT` で写したもの（監査行と Outbox を除く。Q-3c-1 の「DB 不変」の範囲）。
  pub fn domain_dump(&self) -> String {
    let db = self.raw();
    let mut out = String::new();
    for (table, order) in [
      ("scheduler_meta", "id"),
      ("repo_state", "repo_id"),
      ("worker_slots", "repo_id, slot_order"),
      ("tasks", "repo_id, task_order"),
      ("task_issues", "repo_id, task_key, issue_number"),
      ("task_blockers", "repo_id, task_key, issue_number"),
      ("leases", "repo_id, task_key"),
      ("local_deques", "repo_id, worker_id, seq"),
      ("global_queue_entries", "repo_id, seq"),
    ] {
      let mut statement = db.prepare(&format!("SELECT * FROM {table} ORDER BY {order}")).expect("dump query");
      let columns = statement.column_count();
      let rows = statement
        .query_map([], |row| {
          (0..columns)
            .map(|i| row.get::<_, rusqlite::types::Value>(i).map(|v| format!("{v:?}")))
            .collect::<Result<Vec<_>, _>>()
        })
        .expect("rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect");
      out.push_str(&format!("{table}: {rows:?}\n"));
    }
    out
  }

  /// `audit_events` のうち `event_type` の行数。
  pub fn audit_count(&self, event_type: &str) -> i64 {
    self
      .raw()
      .query_row("SELECT count(*) FROM audit_events WHERE event_type = ?1", [event_type], |row| row.get(0))
      .expect("audit count")
  }

  /// `worker_dispatches` に記録した dispatch（`(repo, task, epoch)` の行）。
  pub fn recorded_dispatch(&self, name: &str, task: &TaskUlid, epoch: FencingEpoch) -> Option<String> {
    self
      .raw()
      .query_row(
        "SELECT dispatch_id FROM worker_dispatches WHERE repo_id = ?1 AND task_key = ?2 AND epoch = ?3",
        rusqlite::params![name, task.as_str(), i64::try_from(epoch.get()).expect("epoch")],
        |row| row.get(0),
      )
      .expect("dispatch row")
  }

  pub fn config_hash_in_db(&self) -> String {
    self.raw().query_row("SELECT config_hash FROM scheduler_meta", [], |row| row.get(0)).expect("config hash")
  }

  pub fn rewrite_config(&self, yaml: &str) {
    std::fs::write(self.config_path(), yaml).expect("rewrite config");
  }
}

/// 本番のデーモンループが新しい核で Restarted と初回の巡回を処理し、閉じた受信口で停止する。
pub fn restart_daemon(
  core: worksteal_runtime::RuntimeCore<worksteal_runtime::SqliteStore>,
  driver: &SyncDriver,
  ports: &mut PortBundle<'_>,
  now: u64,
) {
  use worksteal_runtime::{DaemonExit, DaemonRunner, FakeClock, LogLevel, LogSink};
  let (sender, inbox) = std::sync::mpsc::sync_channel(1);
  drop(sender);
  let log = LogSink::new(Box::new(std::io::sink()), LogLevel::Info);
  let mut daemon = DaemonRunner::new(core, driver.clone(), inbox, log, false);
  assert_eq!(daemon.run(Some(ports), &FakeClock::new(TimestampSecs::new(now))), DaemonExit::Stopped);
}
