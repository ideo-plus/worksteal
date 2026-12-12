//! REV47-001：`orca_run_changed`（終了コード 3）で止まった本番のデーモンを、デーモンを止めた状態の
//! `acknowledge-orca-run` で回復する。デーモンが稼働中（本番の排他ロックを持つ）なら DB に触れずに 3。回復では
//! 配送を始めた起動命令を `dead_letter` に移して監査行を書き、今の Run を記録して、対象を一覧で出す。再実行は
//! 0 件で 0。その後はデーモンが起動する。

use worksteal_runtime::{
  InstanceLock, OrcaRunBinding, PortError, PortErrorKind, ReadOnlySnapshot, SocketPath, SqliteStore, StoredMeta,
};

use crate::support::{
  ConfigSpec, Daemon, REPO, RUN_ID, Scratch, bytes, code, fake_command, fake_commands, seed_with_failed_launch, stderr,
  stdout, worksteal, write_config,
};

#[test]
fn acknowledging_the_changed_run_recovers_the_stopped_daemon_and_is_idempotent() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let db = dir.join("s/ws.db");
  std::fs::create_dir_all(dir.join("s")).expect("db dir");
  let mut store = SqliteStore::open(&db, 1_000).expect("open");
  assert_eq!(store.bind_orca_run("run_previous").expect("bind"), OrcaRunBinding::Recorded);
  drop(store);
  let unavailable = PortError::new(PortErrorKind::Unavailable, "the orca runtime is down");
  let seeded = seed_with_failed_launch(&config, 71, unavailable);
  let [(task, epoch)] = seeded.as_slice() else { panic!("one leased task with a failed launch") };
  let (bin, _log) = fake_commands(&dir);
  let config_arg = config.display().to_string();
  let cli = |args: &[&str]| worksteal(&dir, Some(&bin), &[]).args(args).output().expect("worksteal");
  let acknowledge = |extra: &[&str]| cli(&[&["acknowledge-orca-run", "--config", &config_arg][..], extra].concat());

  let work_dir = dir.join("w").display().to_string();
  let lock = InstanceLock::acquire(&SocketPath::for_work_dir(&work_dir).expect("socket")).expect("lock");
  let before = (bytes(&db), bytes(&dir.join("s/ws.db-wal")));
  let refused = acknowledge(&[]);
  assert_eq!(code(&refused), 3, "a running daemon holds the lock: {}", stderr(&refused));
  assert!(stderr(&refused).contains("the daemon is running"), "{}", stderr(&refused));
  assert_eq!((bytes(&db), bytes(&dir.join("s/ws.db-wal"))), before, "the database is untouched");
  drop(lock);
  let stored = ReadOnlySnapshot::inspect(&db).expect("inspect");
  assert_eq!(stored, StoredMeta { orca_run_id: Some("run_previous".into()), open_launches: 1 });

  let stopped = cli(&["daemon", "--config", &config_arg]);
  assert_eq!(code(&stopped), 3, "{}", stderr(&stopped));
  assert!(stderr(&stopped).contains("\"code\":\"orca_run_changed\""), "{}", stderr(&stopped));
  assert!(stderr(&stopped).contains("acknowledge-orca-run"), "the error names the recovery: {}", stderr(&stopped));

  let recovered = acknowledge(&[]);
  assert_eq!(code(&recovered), 0, "{}", stderr(&recovered));
  let listed = format!(
    "orca_run=acknowledged dead_lettered=1\ndead_letter repo={REPO} task_id={} epoch={} effect_type=SpawnWorker \
     previous_status=failed_retry attempts=1\n",
    task.as_str(),
    epoch.get()
  );
  assert_eq!(stdout(&recovered), listed);
  assert!(!stdout(&recovered).contains("/tmp") && !stdout(&recovered).contains("/Users/"), "no path is printed");
  let stored = ReadOnlySnapshot::inspect(&db).expect("inspect");
  assert_eq!(stored, StoredMeta { orca_run_id: Some(RUN_ID.into()), open_launches: 0 });
  let body = bytes(&db);
  assert!(body.windows(19).any(|w| w == b"OrcaRunAcknowledged"), "the audit row and the dead letter are stored");

  let repeated = acknowledge(&["--json"]);
  assert_eq!(code(&repeated), 0, "{}", stderr(&repeated));
  assert_eq!(stdout(&repeated), "{\"orca_run\":\"unchanged\",\"dead_lettered\":0,\"launches\":[]}\n");

  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), false);
  let status = cli(&["status", "--socket", &daemon.socket_arg(), "--json"]);
  assert_eq!(code(&status), 0, "{}", stderr(&status));
  let live = acknowledge(&[]);
  assert_eq!(code(&live), 3, "the running daemon refuses an offline acknowledgement: {}", stderr(&live));
  assert_eq!(daemon.stop(), 0);
}

#[test]
fn acknowledge_orca_run_rejects_usage_and_configuration_errors() {
  let dir = Scratch::new();
  let run = |args: &[&str]| worksteal(&dir, None, &[]).args(args).output().expect("worksteal");
  assert_eq!(code(&run(&["acknowledge-orca-run"])), 64, "--config is required");
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", "/a", "--config", "/b"])), 64);
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", "/a", "extra"])), 64);
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", "/a", "--bogus"])), 64);
  std::fs::write(dir.join("broken.yaml"), "daemon: [").expect("broken");
  let broken = dir.join("broken.yaml").display().to_string();
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", &broken])), 2);
  let config = write_config(&dir, &ConfigSpec { production: false, extra: "", repo_extra: "" });
  let no_handle = run(&["acknowledge-orca-run", "--config", &config.display().to_string()]);
  assert_eq!(code(&no_handle), 2, "orca.caller_handle is required: {}", stderr(&no_handle));
  assert!(!dir.join("s/ws.db").exists(), "no database is created");
}

/// RR47-003(b)：`orca run-current` が失敗したら、DB を開かずに 3 で終える（DB と `-wal` のバイト列は不変）。
#[test]
fn a_failing_run_current_exits_3_without_touching_the_database() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let db = dir.join("s/ws.db");
  std::fs::create_dir_all(dir.join("s")).expect("db dir");
  let mut store = SqliteStore::open(&db, 1_000).expect("open");
  assert_eq!(store.bind_orca_run("run_previous").expect("bind"), OrcaRunBinding::Recorded);
  drop(store);
  let unavailable = PortError::new(PortErrorKind::Unavailable, "the orca runtime is down");
  assert_eq!(seed_with_failed_launch(&config, 72, unavailable).len(), 1, "one leased task with a failed launch");
  let (bin, log) = fake_commands(&dir);
  fake_command(&bin, &log, "orca", "printf '{\"id\":\"r\",\"ok\":false,\"error\":{\"code\":\"down\"}}\\n'; exit 1");
  let wal = dir.join("s/ws.db-wal");
  let before = (bytes(&db), bytes(&wal));
  assert!(!before.0.is_empty(), "the database exists before the run");

  let failed = worksteal(&dir, Some(&bin), &[])
    .args(["acknowledge-orca-run", "--config", &config.display().to_string()])
    .output()
    .expect("worksteal");
  assert_eq!(code(&failed), 3, "{}", stderr(&failed));
  assert!(log.join("orca.args").exists(), "the fake orca was asked for the current run");
  assert_eq!((bytes(&db), bytes(&wal)), before, "the database is untouched");
  let stored = ReadOnlySnapshot::inspect(&db).expect("inspect");
  assert_eq!(stored, StoredMeta { orca_run_id: Some("run_previous".into()), open_launches: 1 });
}
