//! REV46-006：DB に記録した Orca の Run と `orca run-current` の Run が違い、未完了の起動命令が残っているとき、
//! 実バイナリの本番のデーモンは二重起動を避けて終了コード 3 で止まり、受信口を開かない。`doctor` も同じ判定を示す。

use worksteal_runtime::{OrcaRunBinding, PortError, PortErrorKind, SqliteStore};

use crate::support::{
  ConfigSpec, RUN_ID, Scratch, code, fake_commands, seed_with_failed_launch, stderr, stdout, worksteal, write_config,
};

#[test]
fn a_changed_orca_run_with_an_open_launch_stops_the_production_daemon_with_exit_code_3() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let db = dir.join("s/ws.db");
  std::fs::create_dir_all(dir.join("s")).expect("db dir");
  let mut store = SqliteStore::open(&db, 1_000).expect("open");
  assert_eq!(store.bind_orca_run("run_previous").expect("bind"), OrcaRunBinding::Recorded);
  drop(store);
  let unavailable = PortError::new(PortErrorKind::Unavailable, "the orca runtime is down");
  assert_eq!(seed_with_failed_launch(&config, 51, unavailable).len(), 1, "one leased task with a failed launch");
  let (bin, _log) = fake_commands(&dir);
  let config_arg = config.display().to_string();

  let doctor = worksteal(&dir, Some(&bin), &[]).args(["doctor", "--config", &config_arg]).output().expect("doctor");
  assert!(
    stdout(&doctor).contains(
      "fail orca_run_id: the run changed while 1 worker launches are open, 0 worker stops wait for the recorded run \
       and 0 identified worker stops of a previous run still hold new launches; run worksteal acknowledge-orca-run \
       after stopping the service"
    ),
    "{}",
    stdout(&doctor)
  );
  assert_eq!(code(&doctor), 3);

  let started = worksteal(&dir, Some(&bin), &[]).args(["daemon", "--config", &config_arg]).output().expect("daemon");
  assert_eq!(code(&started), 3, "{}", stderr(&started));
  assert!(stderr(&started).contains("\"code\":\"orca_run_changed\""), "{}", stderr(&started));
  assert!(!dir.join("w/worksteal.sock").exists(), "no listener is bound");
  assert_ne!(RUN_ID, "run_previous");
}
