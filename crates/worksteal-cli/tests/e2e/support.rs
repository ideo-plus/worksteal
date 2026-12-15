//! 実バイナリの E2E の共通部品：短い一時ディレクトリ、設定ファイル、偽の外部コマンド、子プロセスのデーモン、
//! 状態を用意した DB。

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use worksteal_domain::{FencingEpoch, GlobalHostBudget, IssueNumber, Permille, PriorityTier, TimestampSecs};
use worksteal_runtime::{
  ControlInput, ControlReply, EnvSnapshot, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca,
  HostBudgetSample, PortBundle, PortError, RepoId, RuntimeInput, StartupOutcome, SyncDriver, TaskControl, TaskUlid,
  TimerInput, WorktreePath,
};

/// ビルド済みの `worksteal`（pre-push 防護が呼ぶものと同じ実行ファイル）。
pub const BIN: &str = env!("CARGO_BIN_EXE_worksteal");
pub const REPO: &str = "acme/alpha";
pub const ORCA_REPO_ID: &str = "00000000-0000-4000-8000-000000000000";
pub const RUN_ID: &str = "run_e2e";
/// 子プロセスへ渡す系統の検索パス（偽のコマンドの後ろに置く）。
pub const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// 受信口を制御ソケットだけにする節。
const QUIET: &str = "webhook:\n  enabled: false\nmetrics:\n  enabled: false\n";

static SEQ: AtomicU32 = AtomicU32::new(0);

/// `/tmp` 直下の短い一時ディレクトリ（ソケットのパス長 103 バイトに収める）。落とすと消える。
pub struct Scratch(PathBuf);

impl Scratch {
  pub fn new() -> Self {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = PathBuf::from(format!("/tmp/wse{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("scratch dir");
    Self(path)
  }

  pub fn path(&self) -> &Path {
    &self.0
  }

  pub fn join(&self, rel: &str) -> PathBuf {
    self.0.join(rel)
  }
}

impl Drop for Scratch {
  fn drop(&mut self) {
    let _ = fs::remove_dir_all(&self.0);
  }
}

/// 設定ファイルの節（`extra` はトップレベルの追加の節で、空なら Webhook と `/metrics` を止める節になる。
/// `repo_extra` はリポジトリの追加のキー）。
pub struct ConfigSpec<'a> {
  pub production: bool,
  pub extra: &'a str,
  pub repo_extra: &'a str,
}

/// 妥当な設定の YAML を `<dir>/worksteal.yaml` に書き、パスを返す。`work_dir` は `<dir>/w`、DB は `<dir>/s/ws.db`。
pub fn write_config(dir: &Scratch, spec: &ConfigSpec<'_>) -> PathBuf {
  let orca = if spec.production { "orca:\n  caller_handle: orca_session_id:e2e\n" } else { "" };
  let yaml = format!(
    "schema_version: 1\ndaemon:\n  work_dir: {w}\n  tick_interval_sec: 1\nstorage:\n  sqlite_path: {db}\n\
     global_limits:\n  heavy_queue:\n    enabled: false\n{extra}{orca}repositories:\n  - repo: {REPO}\n    \
     orca_repo_id: {ORCA_REPO_ID}\n    local_clone_path: {clone}\n    lieutenant_bot: lieutenant\n    max_workers: 2\n    \
     allowed_agents: [claude]\n    allowed_models: [claude-opus-5-5]\n{repo_extra}",
    w = dir.join("w").display(),
    db = dir.join("s/ws.db").display(),
    extra = if spec.extra.is_empty() { QUIET } else { spec.extra },
    clone = dir.join("clone").display(),
    repo_extra = spec.repo_extra,
  );
  let path = dir.join("worksteal.yaml");
  fs::write(&path, yaml).expect("config");
  path
}

/// 偽の外部コマンド。呼ばれるたびに引数を `<log>/<name>.args` へ、環境を `<log>/<name>.env` へ足し、`body` を実行する。
///
/// 一意な一時名へ書いて `0755` を付けてから `rename` で差し替える（RR47-001）。実行されうる名前のファイルを書き込みで
/// 開き直さない。別スレッドの `fork` が一時ファイルの fd を `exec` まで抱える短い窓は残り、その `ETXTBSY` は
/// `BoundedProcessRunner` の再試行が受け持つ。
pub fn fake_command(bin: &Path, log: &Path, name: &str, body: &str) {
  static NEXT: AtomicU32 = AtomicU32::new(0);
  let script = format!(
    "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}/{name}.args'\nenv >> '{log}/{name}.env'\n{body}\n",
    log = log.display()
  );
  let staged = bin.join(format!(".{name}.{}.{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
  fs::write(&staged, script).expect("fake command");
  fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).expect("chmod");
  fs::rename(&staged, bin.join(name)).expect("install fake command");
}

/// 本番のデーモンが起動に使う偽の `orca`（`run-current`・`repo list`・`bot list`・`worker-start --help`）と、
/// 何もしない `gh`・`git`・`heavy-queue`・`lsof`・`sysctl`（`lsof`・`sysctl` は macOS の固定の場所が優先なので、
/// 偽物が使われるのはそこに無い環境だけ）。
pub fn fake_commands(dir: &Scratch) -> (PathBuf, PathBuf) {
  fake_commands_with_orca(dir, "")
}

pub fn fake_commands_with_orca(dir: &Scratch, cases: &str) -> (PathBuf, PathBuf) {
  let (bin, log) = (dir.join("bin"), dir.join("log"));
  fs::create_dir_all(&bin).expect("bin");
  fs::create_dir_all(&log).expect("log");
  let orca = format!(
    "case \"$*\" in\n{cases}\n\
     *run-current*) printf '{{\"id\":\"r\",\"ok\":true,\"result\":{{\"runId\":\"{RUN_ID}\"}}}}\\n' ;;\n\
     *'repo list'*) printf '{{\"id\":\"r\",\"ok\":true,\"result\":{{\"repos\":[{{\"id\":\"{ORCA_REPO_ID}\",\"displayName\":\"alpha\"}}]}}}}\\n' ;;\n\
     *'bot list'*) printf '{{\"id\":\"r\",\"ok\":true,\"result\":{{\"bots\":[{{\"name\":\"lieutenant\"}}]}}}}\\n' ;;\n\
     *'worker-start --help'*) printf 'Usage: --from <handle> --worktree path:<path>\\n' ;;\n\
     *) printf '{{\"id\":\"r\",\"ok\":false,\"error\":{{\"code\":\"unsupported\"}}}}\\n'; exit 1 ;;\n\
     esac"
  );
  fake_command(&bin, &log, "orca", &orca);
  for name in ["gh", "git", "heavy-queue", "lsof", "sysctl"] {
    fake_command(&bin, &log, name, "exit 1");
  }
  (bin, log)
}

/// 一時ディレクトリの `HOME` と、`bin` を先頭に置いた `PATH` だけの環境で `worksteal` を作る。
pub fn worksteal(dir: &Scratch, bin: Option<&Path>, env: &[(&str, &str)]) -> Command {
  let home = dir.join("home");
  fs::create_dir_all(&home).expect("home");
  let path = bin.map_or_else(|| SYSTEM_PATH.to_string(), |bin| format!("{}:{SYSTEM_PATH}", bin.display()));
  let mut command = Command::new(BIN);
  command.env_clear().env("PATH", path).env("HOME", home).envs(env.iter().copied());
  command
}

/// `worksteal <args>` を走らせて出力を返す。
pub fn run(dir: &Scratch, args: &[&str]) -> Output {
  worksteal(dir, None, &[]).args(args).output().expect("run worksteal")
}

pub fn code(output: &Output) -> i32 {
  output.status.code().unwrap_or(-1)
}

pub fn stdout(output: &Output) -> String {
  String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn stderr(output: &Output) -> String {
  String::from_utf8_lossy(&output.stderr).into_owned()
}

/// 子プロセスのデーモン。落とすと `SIGTERM` を送り、止まらなければ `SIGKILL` する。
pub struct Daemon {
  child: Option<Child>,
  pub socket: PathBuf,
  pub stdout_path: PathBuf,
  pub stderr_path: PathBuf,
}

impl Daemon {
  /// `worksteal daemon --config <config> [--dry-run]` を起こし、ソケットが `status` に答えるまで待つ。
  pub fn start(dir: &Scratch, command: Command, dry_run: bool) -> Self {
    if dry_run {
      Self::start_with(dir, command, Some("--dry-run"), "worksteal.dry-run.sock")
    } else {
      Self::start_with(dir, command, None, "worksteal.sock")
    }
  }

  /// `worksteal daemon --config <config> [<flag>]` を起こし、`<work_dir>/<socket>` が `status` に答えるまで待つ。
  pub fn start_with(dir: &Scratch, command: Command, flag: Option<&str>, socket: &str) -> Self {
    let mut command = command;
    let (stdout_path, stderr_path) = (dir.join("daemon.out"), dir.join("daemon.err"));
    command.arg("daemon").arg("--config").arg(dir.join("worksteal.yaml"));
    command.args(flag);
    command
      .stdin(Stdio::null())
      .stdout(fs::File::create(&stdout_path).expect("stdout file"))
      .stderr(fs::File::create(&stderr_path).expect("stderr file"));
    let child = command.spawn().expect("spawn daemon");
    let daemon = Self { child: Some(child), socket: dir.join("w").join(socket), stdout_path, stderr_path };
    let socket = daemon.socket.display().to_string();
    let ready = wait_for(Duration::from_secs(30), || code(&run(dir, &["status", "--socket", &socket])) == 0);
    assert!(
      ready,
      "the daemon answers status; stderr: {}",
      fs::read_to_string(&daemon.stderr_path).unwrap_or_default()
    );
    daemon
  }

  /// `kill -<signal>` を送る。
  pub fn signal(&self, signal: &str) {
    let pid = self.child.as_ref().expect("running").id().to_string();
    let status = Command::new("/bin/kill").arg(format!("-{signal}")).arg(pid).status().expect("kill");
    assert!(status.success());
  }

  pub fn socket_arg(&self) -> String {
    self.socket.display().to_string()
  }

  /// チェックポイント前の WAL を残すため、試験用デーモンを強制終了して回収する。
  pub fn kill(mut self) {
    let mut child = self.child.take().unwrap();
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
  }

  /// `SIGTERM` を送り、終了コードを返す（30 秒以内）。
  pub fn stop(mut self) -> i32 {
    let Some(mut child) = self.child.take() else { return -1 };
    terminate(&mut child)
  }
}

impl Drop for Daemon {
  fn drop(&mut self) {
    if let Some(mut child) = self.child.take() {
      let _ = terminate(&mut child);
    }
  }
}

fn terminate(child: &mut Child) -> i32 {
  let _ = Command::new("/bin/kill").arg("-TERM").arg(child.id().to_string()).status();
  let started = Instant::now();
  while started.elapsed() < Duration::from_secs(30) {
    if let Ok(Some(status)) = child.try_wait() {
      return status.code().unwrap_or(-1);
    }
    thread::sleep(Duration::from_millis(50));
  }
  let _ = child.kill();
  let _ = child.wait();
  -1
}

/// 偽サーバの 1 接続を `within` 以内に受ける（来なければ失敗して試験を塞がない）。受けた接続は読み取りに 10 秒の
/// 期限を置く。
pub fn accept_within(listener: &UnixListener, within: Duration) -> UnixStream {
  listener.set_nonblocking(true).expect("nonblocking");
  let deadline = Instant::now() + within;
  let stream = loop {
    match listener.accept() {
      | Ok((stream, _)) => break stream,
      | Err(error) if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
        thread::sleep(Duration::from_millis(20));
      },
      | Err(error) => panic!("no client connected in time: {error}"),
    }
  };
  stream.set_nonblocking(false).expect("blocking");
  stream.set_read_timeout(Some(Duration::from_secs(10))).expect("read timeout");
  stream
}

pub fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
  let started = Instant::now();
  while started.elapsed() < limit {
    if done() {
      return true;
    }
    thread::sleep(Duration::from_millis(100));
  }
  done()
}

/// ファイルの全バイト（無ければ空）。
pub fn bytes(path: &Path) -> Vec<u8> {
  let mut out = Vec::new();
  if let Ok(mut file) = fs::File::open(path) {
    let _ = file.read_to_end(&mut out);
  }
  out
}

/// 設定ファイルと DB を、フェイクのポートで駆動した核で用意する（Issue ごとに 1 タスク、空きスロットに割り当てる）。
/// 返すのは各タスクと、そのリースの世代。
pub fn seed_leased_tasks(config: &Path, issues: &[u64]) -> Vec<(TaskUlid, FencingEpoch)> {
  seed(config, issues, None)
}

/// `seed_leased_tasks` と同じだが、最初の起動命令の配送を `failure` で失敗させる（再試行できる失敗なら行は
/// `failed_retry` のまま残る）。
pub fn seed_with_failed_launch(config: &Path, issue: u64, failure: PortError) -> Vec<(TaskUlid, FencingEpoch)> {
  seed(config, &[issue], Some(failure))
}

fn seed(config: &Path, issues: &[u64], failure: Option<PortError>) -> Vec<(TaskUlid, FencingEpoch)> {
  let env = EnvSnapshot::default();
  let mut core = StartupOutcome::boot(config, &env, healthy_budget()).expect("boot");
  let root = WorktreePath::parse(&config.parent().expect("test directory").join("seed-trees")).expect("root");
  let sample = HostBudgetSample {
    kern_num_files_ratio: Permille::new(100).expect("permille"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  };
  let (mut github, mut orca, mut git) = (FakeGitHub::new(), FakeOrca::new(), FakeGitWorktree::new(root));
  let failed_launch = failure.is_some();
  if let Some(failure) = failure {
    git.fail_next_prepare(failure);
  }
  let (mut host, mut notifier) = (FakeHostBudget::new(sample), FakeNotifier::new());
  let driver = SyncDriver::new(config.to_path_buf(), env);
  let mut drive = |input: RuntimeInput| {
    let mut ports =
      PortBundle { github: &mut github, orca: &mut orca, git: &mut git, host: &mut host, notifier: &mut notifier };
    driver.drive(&mut core, &mut ports, &worksteal_runtime::FakeClock::new(TimestampSecs::new(1_800_000_000)), input)
  };
  drive(RuntimeInput::Restarted);
  let repo = RepoId::parse(REPO).expect("repo");
  let mut tasks = Vec::new();
  for issue in issues {
    let control = TaskControl::Enqueue {
      repo: repo.clone(),
      linked_issues: vec![IssueNumber::new(*issue).expect("issue")],
      parent_issue: None,
      blocked_by_issues: Vec::new(),
      priority: PriorityTier::Normal,
    };
    let report = drive(RuntimeInput::Control(ControlInput::Task(control)));
    let [ControlReply::Enqueued(task)] = report.replies.as_slice() else { panic!("enqueue: {:?}", report.replies) };
    tasks.push(task.clone());
    drive(RuntimeInput::Timer(TimerInput::ScheduleRound));
  }
  if failed_launch {
    drive(RuntimeInput::Control(ControlInput::Pool(worksteal_runtime::PoolControl::Pause { repo })));
  }
  drop(drive);
  let view = core.view();
  tasks
    .into_iter()
    .map(|task| {
      let key = task.to_key();
      let lease = view.scheduler().pools.iter().flat_map(|pool| pool.tasks.iter()).find(|t| t.key == key);
      let epoch = lease.and_then(|t| t.active_lease).map(|lease| lease.epoch).expect("leased task");
      (task, epoch)
    })
    .collect()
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
