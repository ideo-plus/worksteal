//! SC-026：実バイナリの `daemon --dry-run` は、状態を変える `cmd` を `DryRun`（終了コード 3）で拒否し、DB の本体の
//! バイト列を 1 バイトも変えず、外部コマンドを 1 度も呼ばない。読み取り（`status`・`verify-epoch`）には答える。
//! 読み取り専用で開いた SQLite は、デーモンを止めた後の WAL の DB に空の `-wal` と `-shm` を作りうる（REV47-002）
//! ので、`-wal` は「フレームが無い（空か不在）」を、`-shm` は検査の対象外とする。

use std::fs;

use crate::support::{
  ConfigSpec, Daemon, REPO, Scratch, bytes, code, fake_commands, run, seed_leased_tasks, stderr, stdout, worksteal,
  write_config,
};

#[test]
fn sc_026_dry_run_daemon_refuses_changes_and_touches_neither_the_database_nor_the_ports() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let seeded = seed_leased_tasks(&config, &[21]);
  let [(task, epoch)] = seeded.as_slice() else { panic!("one leased task") };
  let (task, epoch) = (task.as_str().to_string(), epoch.get().to_string());
  let db = dir.join("s/ws.db");
  let before = (bytes(&db), bytes(&dir.join("s/ws.db-wal")));
  assert!(!before.0.is_empty(), "the seeded database exists");
  let (bin, log) = fake_commands(&dir);
  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), true);
  let socket = daemon.socket_arg();
  let target = ["--socket", socket.as_str(), "--repo", REPO];

  let changes: [Vec<&str>; 10] = [
    vec!["pause"],
    vec!["resume"],
    vec!["enqueue", "--issues", "22"],
    vec!["exclude", "--task", &task],
    vec!["unexclude", "--task", &task],
    vec!["recover-task", "--task", &task],
    vec!["reprioritize", "--task", &task, "--priority", "bug-first"],
    vec!["complete-task", "--task", &task],
    vec!["report-complete", "--task", &task, "--epoch", &epoch],
    vec!["report-status", "--task", &task, "--epoch", &epoch, "--pr", "5"],
  ];
  for change in changes {
    let (name, rest) = change.split_first().expect("name");
    let output = run(&dir, &[&[*name][..], &target, rest].concat());
    assert_eq!(code(&output), 3, "{name}: {}", stderr(&output));
    assert!(stderr(&output).contains("rejected: DryRun"), "{name}");
  }
  let reload = run(&dir, &["reload", "--socket", &socket]);
  assert_eq!((code(&reload), stderr(&reload).contains("DryRun")), (3, true));

  let status = run(&dir, &["status", "--socket", &socket, "--json"]);
  assert_eq!(code(&status), 0);
  assert!(stdout(&status).contains("\"Assigned\":1"), "{}", stdout(&status));
  let verified = run(&dir, &[&["verify-epoch"][..], &target, &["--task", &task, "--epoch", &epoch]].concat());
  assert_eq!(code(&verified), 0, "{}", stderr(&verified));
  assert_eq!(daemon.stop(), 0);

  assert_eq!(bytes(&db), before.0, "the database body bytes are unchanged");
  assert_eq!(bytes(&dir.join("s/ws.db-wal")), before.1, "no WAL frame was written");
  let calls: Vec<_> = fs::read_dir(&log).expect("log").filter_map(Result::ok).map(|e| e.file_name()).collect();
  assert!(calls.is_empty(), "no external command ran: {calls:?}");
  assert!(!dir.join("w/worksteal.sock").exists(), "the production socket is never bound");
}
