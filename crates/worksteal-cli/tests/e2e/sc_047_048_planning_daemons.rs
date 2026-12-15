//! SC-047：DB の無い新規導入でも `daemon --dry-run` は空の状態から起動し、DB を作らない。
//! SC-048：観測モードは GitHub を読んで取り込み、割当は予定として出すだけで、Orca・Git・GitHub・状態 DB に書かない。
//! 書き込みの動詞を受けたら記録して失敗するモックの `orca`・`git` を `PATH` に置いて、呼び出しが 0 件であることを見る。

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use crate::support::{
  ConfigSpec, Daemon, Scratch, bytes, code, fake_command, fake_commands_with_orca, run, seed_leased_tasks, stderr,
  stdout, wait_for, worksteal, write_config,
};

const GH_ONE_ISSUE: &str = r#"printf '%s\n' '{"data":{"rateLimit":{"cost":1,"remaining":4000,"resetAt":"2026-12-11T23:51:53Z"},"repository":{"id":"R_x","issues":{"totalCount":1,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[{"number":120,"state":"OPEN","updatedAt":"2026-12-01T00:00:00Z","labels":{"totalCount":0,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[]},"parent":null,"blockedBy":{"totalCount":0,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[]}}]},"pullRequests":{"totalCount":0,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[]}}}}'"#;

/// macOS の固定の場所に `sysctl` が無い環境（CI の Linux）で使われる偽物。割当を止めない使用率を返す。
const HEALTHY_SYSCTL: &str = r"printf '100\n1000\n'";

const WORKER_SHOW: &str =
  r#"*worker-show*) printf '%s\n' '{"id":"r","ok":true,"result":{"projection":{"stage":{"worker":"working"}}}}' ;;"#;

fn free_port() -> u16 {
  TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr").port()
}

fn metrics_status(port: u16) -> String {
  let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect /metrics");
  stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
  stream.write_all(b"GET /metrics HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").expect("request");
  let mut text = String::new();
  let _ = stream.read_to_string(&mut text);
  text
}

fn calls(log: &std::path::Path, name: &str) -> Vec<String> {
  fs::read_to_string(log.join(format!("{name}.args"))).unwrap_or_default().lines().map(str::to_string).collect()
}

fn observe_config(dir: &Scratch, port: u16, production: bool) -> std::path::PathBuf {
  let extra = format!("webhook:\n  enabled: false\nmetrics:\n  enabled: true\n  port: {port}\n");
  write_config(dir, &ConfigSpec { production, extra: &extra, repo_extra: "" })
}

#[test]
fn sc_047_dry_run_without_a_database_starts_empty_and_creates_nothing() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: false, extra: "", repo_extra: "" });
  let config = config.to_str().expect("utf-8");
  let offline = run(&dir, &["status", "--offline", "--config", config]);
  assert_eq!(code(&offline), 0, "{}", stderr(&offline));
  assert!(stdout(&offline).starts_with("database: absent (not created yet)\n"), "{}", stdout(&offline));
  let json = run(&dir, &["status", "--offline", "--config", config, "--json"]);
  assert!(stdout(&json).contains("\"database\":\"absent\""), "{}", stdout(&json));

  let daemon = Daemon::start(&dir, worksteal(&dir, None, &[]), true);
  let status = run(&dir, &["status", "--config", config, "--dry-run", "--json"]);
  assert_eq!(code(&status), 0, "{}", stderr(&status));
  assert!(stdout(&status).contains("\"commit_seq\":"), "{}", stdout(&status));
  assert!(!stdout(&status).contains("\"Assigned\":1"));
  let log = fs::read_to_string(&daemon.stderr_path).unwrap_or_default();
  assert!(log.contains("\"event\":\"database_absent\""), "{log}");
  assert_eq!(daemon.stop(), 0);
  let state: Vec<_> = fs::read_dir(dir.join("s")).map(|d| d.filter_map(Result::ok).collect()).unwrap_or_default();
  assert!(state.is_empty(), "no database, WAL, or index file is created: {state:?}");
}

#[test]
fn sc_048_observe_mode_ingests_and_plans_without_side_effects() {
  let dir = Scratch::new();
  let port = free_port();
  let config = observe_config(&dir, port, false);
  let config = config.to_str().expect("utf-8");
  let (bin, log) = fake_commands_with_orca(&dir, WORKER_SHOW);
  fake_command(&bin, &log, "gh", GH_ONE_ISSUE);
  fake_command(&bin, &log, "sysctl", HEALTHY_SYSCTL);

  let daemon = Daemon::start_with(&dir, worksteal(&dir, Some(&bin), &[]), Some("--observe"), "worksteal.observe.sock");
  let ingested = wait_for(Duration::from_secs(30), || {
    stdout(&run(&dir, &["status", "--config", config, "--observe", "--json"])).contains("\"Queued\":1")
  });
  let status = stdout(&run(&dir, &["status", "--config", config, "--observe", "--json"]));
  assert!(ingested, "Issue #120 becomes a queued task: {status}");
  assert!(!status.contains("\"Assigned\":1"), "{status}");
  let metrics = metrics_status(port);
  assert!(metrics.starts_with("HTTP/1.1 200 "), "{metrics}");
  assert!(metrics.contains("worksteal_active_workers{repo=\"acme/alpha\"} 0"), "{metrics}");
  let paused = run(&dir, &["pause", "--socket", &daemon.socket_arg()]);
  assert!(stderr(&paused).contains("DryRun"), "state changes are refused: {}", stderr(&paused));
  let planned = wait_for(Duration::from_secs(30), || {
    fs::read_to_string(&daemon.stderr_path).unwrap_or_default().contains("\"event\":\"planned_operation\"")
  });
  daemon.signal("HUP");
  let reload_refused = wait_for(Duration::from_secs(30), || {
    fs::read_to_string(&daemon.stderr_path).unwrap_or_default().contains("observe mode does not reload")
  });
  let daemon_log = fs::read_to_string(&daemon.stderr_path).unwrap_or_default();
  assert_eq!(daemon.stop(), 0);

  assert!(planned, "{daemon_log}");
  assert!(reload_refused, "SIGHUP is refused in observe mode: {daemon_log}");
  assert!(daemon_log.contains("\"event\":\"database_absent\""), "{daemon_log}");
  assert!(daemon_log.contains("\"event\":\"poll_completed\"") && daemon_log.contains("\"issues\":1"), "{daemon_log}");
  assert!(daemon_log.contains("TaskAssigned") && daemon_log.contains("SpawnWorker"), "the plan names the launch");
  assert!(!calls(&log, "gh").is_empty(), "GitHub was read");
  let gh = calls(&log, "gh");
  assert!(gh.iter().filter(|line| line.starts_with("api")).all(|line| line.starts_with("api graphql -f query=query ")));
  assert!(gh.iter().all(|line| !line.contains("mutation")), "GitHub is only queried: {gh:?}");
  assert!(calls(&log, "orca").is_empty(), "orca is never called without a dispatch: {:?}", calls(&log, "orca"));
  assert!(calls(&log, "git").is_empty(), "git is never called: {:?}", calls(&log, "git"));
  let state: Vec<_> = fs::read_dir(dir.join("s")).map(|d| d.filter_map(Result::ok).collect()).unwrap_or_default();
  assert!(state.is_empty(), "no database file is created: {state:?}");
  assert!(!dir.join("w/worktrees").exists(), "no child worktree is prepared");
}

#[test]
fn sc_048_observe_mode_on_an_existing_database_reads_worker_status_only() {
  let dir = Scratch::new();
  let port = free_port();
  let config = observe_config(&dir, port, true);
  let seeded = seed_leased_tasks(&config, &[31]);
  assert_eq!(seeded.len(), 1);
  let db = dir.join("s/ws.db");
  let before = bytes(&db);
  let (bin, log) = fake_commands_with_orca(&dir, WORKER_SHOW);
  fake_command(&bin, &log, "gh", GH_ONE_ISSUE);
  fake_command(&bin, &log, "sysctl", HEALTHY_SYSCTL);

  let daemon = Daemon::start_with(&dir, worksteal(&dir, Some(&bin), &[]), Some("--observe"), "worksteal.observe.sock");
  let sampled = wait_for(Duration::from_secs(30), || !calls(&log, "orca").is_empty());
  let status = stdout(&run(&dir, &["status", "--socket", &daemon.socket_arg(), "--json"]));
  assert_eq!(daemon.stop(), 0);

  assert!(sampled, "the leased worker is sampled with worker-show");
  let orca = calls(&log, "orca");
  assert!(
    orca
      .iter()
      .all(|args| args.starts_with("orchestration worker-show --dispatch=") && args.ends_with("--full --json")),
    "only worker-show reaches orca, without --from: {orca:?}"
  );
  assert!(calls(&log, "git").is_empty(), "{:?}", calls(&log, "git"));
  assert!(status.contains("\"Assigned\":1"), "the stored lease is shown as it is: {status}");
  assert_eq!(bytes(&db), before, "the database body bytes are unchanged");
  assert!(bytes(&dir.join("s/ws.db-wal")).is_empty(), "no WAL frame was written");
}
