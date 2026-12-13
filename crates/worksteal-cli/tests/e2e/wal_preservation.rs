use std::{fs, path::Path, process::Command};

use worksteal_runtime::{ReadOnlySnapshot, SqliteStore, StoreError};

use crate::support::{ConfigSpec, Scratch, code, fake_commands, stderr, stdout, worksteal, write_config};

fn leave_committed_wal(db: &Path, sql: &str) {
  let status = Command::new("python3")
    .args([
      "-c",
      "import os, sqlite3, sys
db = sqlite3.connect(sys.argv[1])
assert db.execute('PRAGMA journal_mode').fetchone() == ('wal',)
db.execute('PRAGMA wal_autocheckpoint=0')
db.execute('BEGIN')
db.execute(sys.argv[2])
db.commit()
os._exit(73)",
    ])
    .arg(db)
    .arg(sql)
    .status()
    .unwrap();
  assert_eq!(status.code(), Some(73));
}

#[test]
fn rejected_wal_is_preserved_on_all_startup_paths() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let db = dir.join("s/ws.db");
  let wal = dir.join("s/ws.db-wal");
  drop(SqliteStore::open(&db, 1000).unwrap());
  let main = fs::read(&db).unwrap();
  leave_committed_wal(&db, "DROP INDEX outbox_entries_owner");
  let frames = fs::read(&wal).unwrap();
  assert!(frames.len() > 32);
  assert!(fs::read(&db).unwrap() == main);
  assert!(matches!(ReadOnlySnapshot::inspect(&db), Err(StoreError::SchemaMismatch)));
  assert!(matches!(ReadOnlySnapshot::load(&db), Err(StoreError::SchemaMismatch)));
  let (bin, _) = fake_commands(&dir);
  for (args, diagnostic) in [
    (&["doctor"][..], "fail database: not a worksteal database of this schema"),
    (&["status", "--offline"], "the database cannot be read"),
    (&["daemon", "--dry-run"], "\"code\":\"database_unreadable\""),
    (&["daemon"], "\"code\":\"store_failed\""),
  ] {
    let output = worksteal(&dir, Some(&bin), &[]).args(args).arg("--config").arg(&config).output().unwrap();
    let report = format!("{} {}", stdout(&output), stderr(&output));
    assert_eq!(code(&output), 3, "{args:?} {report}");
    assert!(report.contains(diagnostic), "{args:?} {report}");
    let wal_matches = fs::read(&wal).is_ok_and(|after| after == frames);
    let main_matches = fs::read(&db).unwrap() == main;
    assert!(
      wal_matches && main_matches,
      "{args:?} main_matches={main_matches} wal_matches={wal_matches} wal_exists={}",
      wal.exists()
    );
  }
}

#[test]
fn healthy_committed_wal_resumes() {
  let dir = Scratch::new();
  let db = dir.join("s/ws.db");
  drop(SqliteStore::open(&db, 1000).unwrap());
  leave_committed_wal(&db, "UPDATE scheduler_meta SET orca_run_id='run_recovered'");
  assert!(fs::metadata(dir.join("s/ws.db-wal")).unwrap().len() > 32);
  let mut store = SqliteStore::open(&db, 1000).unwrap();
  assert_eq!(store.bind_orca_run("run_recovered").unwrap(), worksteal_runtime::OrcaRunBinding::Unchanged);
}

#[test]
fn incomplete_wal_pairs_are_rejected_without_touching_either_file() {
  use std::{process::Stdio, time::Duration};

  let original = Scratch::new();
  let db = original.join("source.db");
  drop(SqliteStore::open(&db, 1000).unwrap());
  leave_committed_wal(&db, "UPDATE scheduler_meta SET orca_run_id='run_recovered'");
  let frames = fs::read(original.join("source.db-wal")).unwrap();
  assert!(frames.len() > 32);

  let mut failures = Vec::new();
  for empty in [true, false] {
    for (args, diagnostic) in [
      (&["doctor"][..], "fail database: nonempty WAL with empty or missing database"),
      (&["status", "--offline"], "STORE_INCOMPLETE_WAL"),
      (&["daemon", "--dry-run"], "\"code\":\"incomplete_wal\""),
      (&["daemon"], "\"code\":\"incomplete_wal\""),
    ] {
      let dir = Scratch::new();
      let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
      let (bin, _) = fake_commands(&dir);
      fs::create_dir_all(dir.join("s")).unwrap();
      let db = dir.join("s/ws.db");
      let wal = dir.join("s/ws.db-wal");
      if empty {
        fs::write(&db, []).unwrap();
      }
      fs::write(&wal, &frames).unwrap();
      let mut child = worksteal(&dir, Some(&bin), &[])
        .args(args)
        .arg("--config")
        .arg(config)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
      if !crate::support::wait_for(Duration::from_secs(10), || child.try_wait().unwrap().is_some()) {
        child.kill().unwrap();
      }
      let output = child.wait_with_output().unwrap();
      let exit = output.status.code();
      let report = format!("{} {}", stdout(&output), stderr(&output));
      let main_ok = if empty { fs::read(&db).is_ok_and(|bytes| bytes.is_empty()) } else { !db.try_exists().unwrap() };
      let wal_ok = fs::read(&wal).is_ok_and(|bytes| bytes == frames);
      if exit != Some(3) || !main_ok || !wal_ok || !report.contains(diagnostic) {
        failures.push(format!("{args:?} empty={empty} exit={exit:?} main_ok={main_ok} wal_ok={wal_ok} {report}"));
      }
    }
  }
  assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn empty_file_without_wal_can_be_initialized() {
  let dir = Scratch::new();
  let db = dir.join("empty.db");
  fs::write(&db, []).unwrap();
  drop(SqliteStore::open(&db, 1000).unwrap());
  ReadOnlySnapshot::inspect(&db).unwrap();
}

#[test]
fn dangling_database_link_preserves_daemon_wal_on_every_startup_path() {
  use crate::support::Daemon;
  use std::os::unix::fs::symlink;

  let source = Scratch::new();
  write_config(&source, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  fs::create_dir_all(source.join("s")).unwrap();
  fs::write(source.join("s/state.db"), []).unwrap();
  symlink("state.db", source.join("s/ws.db")).unwrap();
  let (bin, _) = fake_commands(&source);
  let daemon = Daemon::start(&source, worksteal(&source, Some(&bin), &[]), false);
  let paused = crate::support::run(&source, &["pause", "--socket", &daemon.socket_arg()]);
  assert_eq!(code(&paused), 0, "{}", stderr(&paused));
  daemon.kill();
  let frames = fs::read(source.join("s/state.db-wal")).unwrap();
  assert!(frames.len() > 32);
  ReadOnlySnapshot::inspect(&source.join("s/ws.db")).unwrap();

  let mut failures = Vec::new();
  for (args, expected) in [
    (&["doctor"][..], "fail database: nonempty WAL with empty or missing database"),
    (&["status", "--offline"], "STORE_INCOMPLETE_WAL"),
    (&["daemon", "--dry-run"], "\"code\":\"incomplete_wal\""),
    (&["daemon"], "\"code\":\"incomplete_wal\""),
  ] {
    let dir = Scratch::new();
    let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
    fs::create_dir_all(dir.join("s")).unwrap();
    let alias = dir.join("s/ws.db");
    let wal = dir.join("s/state.db-wal");
    symlink("state.db", &alias).unwrap();
    fs::write(&wal, &frames).unwrap();
    let output = worksteal(&dir, Some(&bin), &[]).args(args).arg("--config").arg(config).output().unwrap();
    let report = format!("{} {}", stdout(&output), stderr(&output));
    if code(&output) != 3 || !report.contains(expected) {
      failures.push(format!("{args:?} exit={} {report}", code(&output)));
    }
    assert_eq!(fs::read_link(alias).unwrap(), Path::new("state.db"));
    assert!(fs::symlink_metadata(dir.join("s/state.db")).unwrap_err().kind() == std::io::ErrorKind::NotFound);
    assert!(fs::read(wal).unwrap() == frames);
  }
  assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn dangling_database_link_without_wal_initializes_target() {
  use crate::support::Daemon;
  use std::os::unix::fs::symlink;

  let dir = Scratch::new();
  write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  fs::create_dir_all(dir.join("s")).unwrap();
  let alias = dir.join("s/ws.db");
  let target = dir.join("s/state.db");
  symlink("state.db", &alias).unwrap();
  let (bin, _) = fake_commands(&dir);
  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), false);
  assert_eq!(daemon.stop(), 0);
  assert_eq!(fs::read_link(&alias).unwrap(), Path::new("state.db"));
  let meta = fs::symlink_metadata(&target).unwrap();
  assert!(meta.is_file() && meta.len() > 0);
  ReadOnlySnapshot::inspect(&alias).unwrap();
}
