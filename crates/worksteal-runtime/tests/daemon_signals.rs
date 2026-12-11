//! `DaemonProcess` を実シグナルで動かす（`SIGHUP` で再読込、`SIGTERM` で正常停止）。シグナルはプロセス全体に
//! 届くので、この試験だけを別の試験バイナリに置く。`--dry-run` で起動し、外部コマンドのポートを使わない。

use std::process::Command;
use std::thread;
use std::time::Duration;

use worksteal_domain::{DomainError, GlobalHostBudget, Permille, TimestampSecs};
use worksteal_runtime::{
  ControlClient, ControlClientError, ControlCommand, ControlErrorCode, ControlRequest, ControlSocketServer, DaemonExit,
  DaemonProcess, DaemonRunner, EnvSnapshot, FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier,
  FakeOrca, HostBudgetSample, ListenerSet, LogLevel, LogSink, PortBundle, RepoId, ShutdownPlan, SignalThread,
  SocketPath, StartupOutcome, SyncDriver, TaskUlid, WorktreePath,
};

fn config(dir: &std::path::Path, caller_handle: bool) -> String {
  let handle = if caller_handle { "orca:\n  caller_handle: orca_session_id:test\n" } else { "" };
  format!(
    "schema_version: 1\ndaemon:\n  work_dir: {w}\n  tick_interval_sec: 1\nstorage:\n  sqlite_path: {db}\n\
     webhook:\n  enabled: false\n{handle}repositories:\n  - repo: acme/alpha\n    orca_repo_id: 00000000-0000-4000-8000-000000000000\n    \
     local_clone_path: /srv/repos/r0\n    lieutenant_bot: lieutenant\n    max_workers: 1\n    allowed_agents: [antigravity]\n    \
     allowed_models: [gemini-4-neon-medium]\n",
    w = dir.join("w").display(),
    db = dir.join("s").join("worksteal.db").display(),
  )
}

fn budget() -> GlobalHostBudget {
  GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(100).expect("permille"),
    max_kern_num_files_permille: Permille::new(900).expect("permille"),
    active_lean_builds: 0,
    max_lean_builds: 1,
    active_apalache_runs: 0,
    max_apalache_runs: 1,
  }
}

fn send(
  socket: &SocketPath,
  command: ControlCommand,
) -> Result<worksteal_runtime::ControlResponse, ControlClientError> {
  ControlClient::new(socket.clone()).send(&ControlRequest { id: "t".into(), command })
}

fn kill(signal: &str) {
  let status = Command::new("/bin/kill").arg(signal).arg(std::process::id().to_string()).status().expect("kill");
  assert!(status.success());
}

/// シグナルはプロセス全体に届くので、2 つの流れを 1 つの試験の中で順に行う。
#[test]
fn signals_reload_and_stop_the_daemon() {
  dry_run_process_survives_sighup_and_stops_cleanly_on_sigterm();
  sighup_reloads_the_configuration_of_a_running_loop();
}

/// 起動順序（設定 → ロック → DB 読み取り専用 → 制御ソケット）・`--dry-run` の拒否・`SIGHUP`・`SIGTERM` の正常停止
/// （終了コード 0、ソケット掃除、ロック解放）を 1 本の流れで確かめる。
fn dry_run_process_survives_sighup_and_stops_cleanly_on_sigterm() {
  let dir = tempfile::Builder::new().prefix("wss").tempdir_in("/tmp").expect("tempdir");
  let path = dir.path().join("worksteal.yaml");
  std::fs::write(&path, config(dir.path(), false)).expect("config");
  let validated = StartupOutcome::validate_config(&path, &EnvSnapshot::default()).expect("valid");
  drop(StartupOutcome::open(validated, budget()).expect("create the database"));
  let socket = SocketPath::for_work_dir(&dir.path().join("w").display().to_string()).expect("socket");

  let daemon = DaemonProcess::new(&path, true);
  let running = thread::spawn(move || daemon.run());
  let mut status = Err(ControlClientError::Unreachable);
  for _ in 0..100 {
    status = send(&socket, ControlCommand::Status { repo: None });
    if status.is_ok() {
      break;
    }
    thread::sleep(Duration::from_millis(50));
  }
  assert!(status.expect("status").outcome.is_ok());
  let second = DaemonProcess::new(&path, true).run();
  assert_eq!(second, 3, "a second daemon is refused by the instance lock");
  let pause = send(&socket, ControlCommand::Pause { repo: None }).expect("answered");
  assert_eq!(pause.outcome, Err(ControlErrorCode::DryRun));
  let task = TaskUlid::parse("01JF0000000000000000000000").expect("ulid");
  let repo = RepoId::parse("acme/alpha").expect("repo");
  let verify = send(&socket, ControlCommand::VerifyEpoch { repo, task, epoch: 1 }).expect("answered");
  assert_eq!(verify.outcome, Err(ControlErrorCode::Domain(DomainError::StaleEpoch)), "read-only commands are answered");

  kill("-HUP");
  thread::sleep(Duration::from_millis(300));
  assert!(send(&socket, ControlCommand::Status { repo: None }).is_ok(), "the daemon survives SIGHUP");
  kill("-TERM");
  let (done, finished) = std::sync::mpsc::channel();
  thread::spawn(move || done.send(running.join().expect("daemon thread")));
  let code = finished.recv_timeout(Duration::from_secs(30)).expect("stopped within the shutdown plan");
  assert_eq!(code, 0);
  assert!(!socket.as_path().exists(), "the socket file is removed");
  assert_eq!(send(&socket, ControlCommand::Status { repo: None }).map(|_| ()), Err(ControlClientError::Unreachable));
  drop(worksteal_runtime::InstanceLock::acquire(socket.dir()).expect("the lock is released"));
}

/// 本番モードで `orca.caller_handle` がなければ、DB を作らずに終了コード 2 で止まる。
#[test]
fn a_production_daemon_without_caller_handle_stops_with_exit_code_2_before_the_database() {
  let dir = tempfile::Builder::new().prefix("wsc").tempdir_in("/tmp").expect("tempdir");
  let path = dir.path().join("worksteal.yaml");
  std::fs::write(&path, config(dir.path(), false)).expect("config");
  assert_eq!(DaemonProcess::new(&path, false).run(), 2);
  assert!(!dir.path().join("s").exists(), "no database directory is created");
  assert!(!dir.path().join("w").exists(), "no socket directory is created");
}

/// 本番の書き込み口（SQLite）で回るループに `SIGHUP` を送ると、書き換えた設定（`max_workers` 1 → 2）が適用され、
/// `SIGTERM` で停止する。
fn sighup_reloads_the_configuration_of_a_running_loop() {
  let dir = tempfile::Builder::new().prefix("wsh").tempdir_in("/tmp").expect("tempdir");
  let path = dir.path().join("worksteal.yaml");
  std::fs::write(&path, config(dir.path(), false)).expect("config");
  let validated = StartupOutcome::validate_config(&path, &EnvSnapshot::default()).expect("valid");
  let core = StartupOutcome::open(validated, budget()).expect("open");
  let socket = SocketPath::for_work_dir(&dir.path().join("w").display().to_string()).expect("socket");
  let (inbox_sender, inbox) = std::sync::mpsc::sync_channel(64);
  let signals = SignalThread::spawn(inbox_sender.clone()).expect("signals");
  let mut listeners = ListenerSet::new();
  listeners.spawn_control(ControlSocketServer::bind(&socket).expect("bind"), inbox_sender).expect("control");
  let client_socket = socket.clone();
  let client_path = path.clone();
  let client = thread::spawn(move || {
    let max_workers = || {
      send(&client_socket, ControlCommand::Status { repo: None })
        .ok()
        .and_then(|r| r.outcome.ok())
        .and_then(|status| status["pools"][0]["max_workers"].as_u64())
    };
    let mut before = None;
    for _ in 0..100 {
      before = max_workers();
      if before.is_some() {
        break;
      }
      thread::sleep(Duration::from_millis(50));
    }
    let grown = std::fs::read_to_string(&client_path).expect("yaml").replace("max_workers: 1", "max_workers: 2");
    std::fs::write(&client_path, grown).expect("rewrite");
    kill("-HUP");
    let mut after = None;
    for _ in 0..100 {
      after = max_workers();
      if after == Some(2) {
        break;
      }
      thread::sleep(Duration::from_millis(50));
    }
    kill("-TERM");
    (before, after)
  });
  let root = WorktreePath::parse(&dir.path().join("trees")).expect("root");
  let sample = HostBudgetSample {
    kern_num_files_ratio: Permille::new(100).expect("p"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  };
  let (mut github, mut orca, mut git) = (FakeGitHub::new(), FakeOrca::new(), FakeGitWorktree::new(root));
  let (mut host, mut notifier) = (FakeHostBudget::new(sample), FakeNotifier::new());
  let driver = SyncDriver::new(path.clone(), EnvSnapshot::default());
  let mut runner =
    DaemonRunner::new(core, driver, inbox, LogSink::new(Box::new(std::io::sink()), LogLevel::Info), false);
  let mut ports =
    Some(PortBundle { github: &mut github, orca: &mut orca, git: &mut git, host: &mut host, notifier: &mut notifier });
  let exit = runner.run(&mut ports, &FakeClock::new(TimestampSecs::new(1_800_000_000)));
  drop(runner);
  signals.stop();
  assert!(listeners.stop(&ShutdownPlan::within(Duration::from_secs(10))));
  assert_eq!(exit, DaemonExit::Stopped, "SIGTERM stops the loop");
  assert_eq!(client.join().expect("client"), (Some(1), Some(2)), "SIGHUP applied the rewritten max_workers");
}
