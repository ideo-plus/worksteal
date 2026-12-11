//! `DaemonProcess` を実シグナルで動かす（`SIGHUP` で再読込、`SIGTERM` で正常停止）。シグナルはプロセス全体に
//! 届くので、この試験だけを別の試験バイナリに置く。`--dry-run` で起動し、外部コマンドのポートを使わない。

use std::process::Command;
use std::thread;
use std::time::Duration;

use worksteal_domain::{DomainError, GlobalHostBudget, Permille};
use worksteal_runtime::{
  ControlClient, ControlClientError, ControlCommand, ControlErrorCode, ControlRequest, DaemonProcess, EnvSnapshot,
  RepoId, SocketPath, StartupOutcome, TaskUlid,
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

/// 起動順序（設定 → ロック → DB 読み取り専用 → 制御ソケット）・`--dry-run` の拒否・`SIGHUP`・`SIGTERM` の正常停止
/// （終了コード 0、ソケット掃除、ロック解放）を 1 本の流れで確かめる。
#[test]
fn a_dry_run_daemon_reloads_on_sighup_and_stops_cleanly_on_sigterm() {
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
