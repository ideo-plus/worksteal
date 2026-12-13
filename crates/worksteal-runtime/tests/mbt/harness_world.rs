//! 実物の `RuntimeCore`＋`SyncDriver`＋6 フェイク＋一時 `SqliteStore`。
//!
//! `daemonRestart` は同じ設定ファイルと SQLite から起動し直す（フェイクは外部の世界なので引き継ぐ）。
//! Quint の時刻 `now` は `BASE_SECS + now` として核へ渡す。

use std::path::{Path, PathBuf};

use tempfile::TempDir;
use worksteal_domain::{GlobalHostBudget, Permille, RepoPool, Task, TimestampSecs, WorktreePolicy};
use worksteal_runtime::{
  DriveReport, EnvSnapshot, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, HeartbeatInput,
  HostBudgetSample, LieutenantNotice, PortBundle, RuntimeCore, RuntimeInput, SqliteStore, StartupOutcome, SyncDriver,
  TaskUlid, WorkerId, WorktreePath,
};

use crate::key_map::{KeyMap, REPO_NAMES};

/// Quint の `now = 0` に当たる核の時刻。
pub const BASE_SECS: u64 = 1_000_000;
const SECRET_ENV: &str = "WORKSTEAL_WEBHOOK_SECRET";

/// 設定ファイルに書くリポジトリの可変部分（Quint の `max_workers` と `unpushed_diff_policy`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepoKnobs {
  /// 同時ワーカー数の上限。
  pub max_workers: u64,
  /// 未 push 差分の方針。
  pub policy: WorktreePolicy,
}

/// 前の担当の dispatch（`worker_dispatches` の行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorDispatch {
  /// 旧ワーカー。
  pub worker: WorkerId,
  /// 旧世代。
  pub epoch: u64,
  /// 旧作業ツリー。
  pub worktree: Option<PathBuf>,
}

/// ハーネスの世界。
pub struct HarnessWorld {
  dir: TempDir,
  core: Option<RuntimeCore<SqliteStore>>,
  /// GitHub。
  pub github: FakeGitHub,
  /// Orca。
  pub orca: FakeOrca,
  /// Git 作業ツリー。
  pub git: FakeGitWorktree,
  /// ホスト資源。
  pub host: FakeHostBudget,
  /// 担当 Orca Bot。
  pub notifier: FakeNotifier,
  /// キーの対応。
  pub keys: KeyMap,
  /// 設定ファイルに書いた現行のリポジトリ設定。
  pub knobs: [RepoKnobs; 2],
}

impl HarnessWorld {
  /// Quint の `init` に合わせて起動する（ホスト資源は Quint の初期値 `200‰・0・0` を標本として送る）。
  pub fn start() -> Result<Self, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = WorktreePath::parse(&dir.path().join("worktrees")).map_err(|e| e.to_string())?;
    let sample = host_sample(200, 0, 0)?;
    let knobs = [
      RepoKnobs { max_workers: 2, policy: WorktreePolicy::HandoverOrEscalate },
      RepoKnobs { max_workers: 1, policy: WorktreePolicy::HandoverOrEscalate },
    ];
    let mut world = Self {
      dir,
      core: None,
      github: FakeGitHub::new(),
      orca: FakeOrca::new(),
      git: FakeGitWorktree::new(root),
      host: FakeHostBudget::new(sample),
      notifier: FakeNotifier::new(),
      keys: KeyMap::default(),
      knobs,
    };
    world.write_config(true)?;
    world.boot(0, (200, 0, 0))?;
    world.bind_workers()?;
    Ok(world)
  }

  fn config_path(&self) -> PathBuf {
    self.dir.path().join("worksteal.yaml")
  }

  fn db_path(&self) -> PathBuf {
    self.dir.path().join("state").join("worksteal.db")
  }

  /// 現行の `knobs` で設定ファイルを書く。`valid = false` なら構文の壊れた YAML を書く。
  pub fn write_config(&self, valid: bool) -> Result<(), String> {
    let text = if valid { config_yaml(&self.db_path(), &self.knobs) } else { "repositories: [\n  - {".to_string() };
    std::fs::write(self.config_path(), text).map_err(|e| e.to_string())
  }

  /// 同じ設定ファイルと DB から起動し、`Restarted` とホスト資源の標本を流す。
  pub fn boot(&mut self, quint_now: u64, host: (u64, u64, u64)) -> Result<(), String> {
    self.core = None;
    let core = StartupOutcome::boot(&self.config_path(), &env(), healthy_budget()?).map_err(|e| format!("{e:?}"))?;
    self.core = Some(core);
    self.drive_ok(RuntimeInput::Restarted, quint_now)?;
    self.drive_ok(
      RuntimeInput::Heartbeat(HeartbeatInput::HostSampled(Ok(host_sample(host.0, host.1, host.2)?))),
      quint_now,
    )
  }

  fn bind_workers(&mut self) -> Result<(), String> {
    let mut next = 1;
    for name in REPO_NAMES {
      let repo = worksteal_runtime::RepoId::parse(name).map_err(|e| e.to_string())?;
      let pool = self.pool(&repo).ok_or("pool missing after boot")?.clone();
      for slot in &pool.slots {
        let id = self.core()?.view().interns().worker_id(slot.worker_key).ok_or("worker id")?.clone();
        self.keys.bind_worker(next, id);
        next += 1;
      }
    }
    if next == 4 { Ok(()) } else { Err(format!("expected 3 workers after boot, found {}", next - 1)) }
  }

  /// 核。
  pub fn core(&self) -> Result<&RuntimeCore<SqliteStore>, String> {
    self.core.as_ref().ok_or_else(|| "core is down".to_string())
  }

  /// 1 入力を同期ドライバで流す（時刻は Quint の `now`）。
  pub fn drive(&mut self, input: RuntimeInput, quint_now: u64) -> Result<DriveReport, String> {
    let driver = SyncDriver::new(self.config_path(), env());
    let mut ports = PortBundle {
      github: &mut self.github,
      orca: &mut self.orca,
      git: &mut self.git,
      host: &mut self.host,
      notifier: &mut self.notifier,
    };
    let core = self.core.as_mut().ok_or("core is down")?;
    let report = driver.drive(core, &mut ports, &worksteal_runtime::FakeClock::new(rust_time(quint_now)), input);
    match &report.fatal {
      | Some(fatal) => Err(format!("fatal: {fatal:?}")),
      | None => Ok(report),
    }
  }

  fn drive_ok(&mut self, input: RuntimeInput, quint_now: u64) -> Result<(), String> {
    self.drive(input, quint_now).map(|_| ())
  }

  /// リポジトリのプール。
  pub fn pool(&self, repo: &worksteal_runtime::RepoId) -> Option<&RepoPool> {
    let view = self.core.as_ref()?.view();
    let key = view.interns().repo_key(repo)?;
    let index = view.scheduler().find_pool_index(key)?;
    view.scheduler().pools.get(index)
  }

  /// Quint のタスクに当たる Rust のタスク（とその Quint のリポジトリ）。
  pub fn task(&self, quint: u64) -> Option<(u64, &Task)> {
    let ulid = self.keys.task(quint)?;
    let key = ulid.to_key();
    REPO_NAMES.iter().enumerate().find_map(|(index, name)| {
      let repo = worksteal_runtime::RepoId::parse(name).ok()?;
      let task = self.pool(&repo)?.tasks.iter().find(|t| t.key == key)?;
      Some((u64::try_from(index + 1).ok()?, task))
    })
  }

  /// Outbox に積んだ `InterruptWorker` の世代（確定順）。
  pub fn interrupt_epochs(&self) -> Result<Vec<u64>, String> {
    let db = rusqlite::Connection::open(self.db_path()).map_err(|e| e.to_string())?;
    let mut statement = db
      .prepare(
        "SELECT epoch FROM outbox_entries WHERE effect_type = 'InterruptWorker' ORDER BY commit_seq, effect_index",
      )
      .map_err(|e| e.to_string())?;
    let rows = statement.query_map([], |row| row.get::<_, i64>(0)).map_err(|e| e.to_string())?;
    rows.map(|row| row.map_err(|e| e.to_string()).and_then(|v| u64::try_from(v).map_err(|e| e.to_string()))).collect()
  }

  /// Outbox に積んだ起動命令（`SpawnWorker`・`ResumeWorker`）の数。
  pub fn launch_count(&self) -> Result<u64, String> {
    let db = rusqlite::Connection::open(self.db_path()).map_err(|e| e.to_string())?;
    let count: i64 = db
      .query_row(
        "SELECT count(*) FROM outbox_entries WHERE effect_type IN ('SpawnWorker', 'ResumeWorker')",
        [],
        |row| row.get(0),
      )
      .map_err(|e| e.to_string())?;
    u64::try_from(count).map_err(|e| e.to_string())
  }

  /// タスクの最後の `TaskEscalated` の理由（監査行の `reason`）。
  pub fn last_escalation_reason(&self, task: &TaskUlid) -> Result<Option<String>, String> {
    let db = rusqlite::Connection::open(self.db_path()).map_err(|e| e.to_string())?;
    let summary: Option<String> = db
      .query_row(
        "SELECT summary FROM audit_events WHERE event_type = 'TaskEscalated' AND task_key = ?1 ORDER BY id DESC LIMIT 1",
        [task.as_str()],
        |row| row.get(0),
      )
      .map(Some)
      .or_else(|error| if error == rusqlite::Error::QueryReturnedNoRows { Ok(None) } else { Err(error.to_string()) })?;
    let Some(summary) = summary else { return Ok(None) };
    let json: serde_json::Value = serde_json::from_str(&summary).map_err(|e| e.to_string())?;
    Ok(json.get("reason").and_then(serde_json::Value::as_str).map(str::to_string))
  }

  /// タスクの最新の dispatch。
  pub fn prior_dispatch(
    &self,
    repo: &worksteal_runtime::RepoId,
    task: &TaskUlid,
  ) -> Result<Option<PriorDispatch>, String> {
    let db = rusqlite::Connection::open(self.db_path()).map_err(|e| e.to_string())?;
    let row = db.query_row(
      "SELECT worker_id, epoch, worktree_path FROM worker_dispatches WHERE repo_id = ?1 AND task_key = ?2 \
       ORDER BY epoch DESC LIMIT 1",
      [repo.as_str(), task.as_str()],
      |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, Option<String>>(2)?)),
    );
    match row {
      | Ok((worker, epoch, worktree)) => Ok(Some(PriorDispatch {
        worker: WorkerId::parse(&worker).map_err(|e| e.to_string())?,
        epoch: u64::try_from(epoch).map_err(|e| e.to_string())?,
        worktree: worktree.map(PathBuf::from),
      })),
      | Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
      | Err(error) => Err(error.to_string()),
    }
  }

  /// 届いた `Escalated` 通知の (冪等キー, 理由コード)。
  pub fn escalation_notices(&self) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = self
      .notifier
      .delivered()
      .iter()
      .filter_map(|message| match &message.body {
        | LieutenantNotice::Escalated { reason, .. } => {
          Some((message.idempotency_key.as_str().to_string(), format!("{reason:?}")))
        },
        | _ => None,
      })
      .collect();
    out.sort();
    out.dedup();
    out
  }
}

/// Quint の時刻 → 核の時刻。
pub const fn rust_time(quint_now: u64) -> TimestampSecs {
  TimestampSecs::new(BASE_SECS + quint_now)
}

/// ホスト資源の標本。
pub fn host_sample(kern: u64, lean: u64, apalache: u64) -> Result<HostBudgetSample, String> {
  let ratio = u16::try_from(kern).map_err(|e| e.to_string())?;
  Ok(HostBudgetSample {
    kern_num_files_ratio: Permille::new(ratio).map_err(|e| format!("{e:?}"))?,
    active_lean_builds: u16::try_from(lean).map_err(|e| e.to_string())?,
    active_apalache_runs: u16::try_from(apalache).map_err(|e| e.to_string())?,
  })
}

fn env() -> EnvSnapshot {
  EnvSnapshot::from_names([SECRET_ENV])
}

fn healthy_budget() -> Result<GlobalHostBudget, String> {
  let permille = |v| Permille::new(v).map_err(|e| format!("{e:?}"));
  Ok(GlobalHostBudget {
    kern_num_files_ratio_permille: permille(200)?,
    max_kern_num_files_permille: permille(500)?,
    active_lean_builds: 0,
    max_lean_builds: 1,
    active_apalache_runs: 0,
    max_apalache_runs: 1,
  })
}

/// Quint の既定値（無活動 900 秒・猶予 120 秒・試行 3 回・バックオフ 30/120/300 秒・古い PR 3600 秒・閉じ確認 120 秒・
/// ファイル記述子 0.50・Lean 1・Apalache 1）はスキーマの既定値と同じなので書かない。
fn config_yaml(db: &Path, knobs: &[RepoKnobs; 2]) -> String {
  let mut out = format!(
    "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\nstorage:\n  sqlite_path: {}\nwebhook:\n  secret_env: {SECRET_ENV}\n\
     repositories:\n",
    db.display()
  );
  for (index, (name, knob)) in REPO_NAMES.iter().zip(knobs).enumerate() {
    let policy = match knob.policy {
      | WorktreePolicy::HandoverOrEscalate => "handover_or_escalate",
      | WorktreePolicy::EscalateOnly => "escalate_only",
    };
    out.push_str(&format!(
      "  - repo: {name}\n    orca_repo_id: 00000000-0000-4000-8000-{index:012}\n    local_clone_path: /srv/repos/r{index}\n    \
       lieutenant_bot: lieutenant\n    max_workers: {}\n    allowed_agents: [antigravity]\n    \
       allowed_models: [gemini-4-neon-medium]\n    forbidden_models: [\"*high*\"]\n    worktree:\n      \
       unpushed_diff_policy: {policy}\n",
      knob.max_workers
    ));
  }
  out
}

impl HarnessWorld {
  /// ワーカーの最後の dispatch の世代。
  pub fn last_epoch_of_worker(&self, worker: &WorkerId) -> Result<Option<u64>, String> {
    let db = rusqlite::Connection::open(self.db_path()).map_err(|e| e.to_string())?;
    let epoch: Option<i64> = db
      .query_row("SELECT max(epoch) FROM worker_dispatches WHERE worker_id = ?1", [worker.as_str()], |row| row.get(0))
      .map_err(|e| e.to_string())?;
    epoch.map(|e| u64::try_from(e).map_err(|err| err.to_string())).transpose()
  }
}
