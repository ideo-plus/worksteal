//! 同時期限の配送と、先行する起動応答の取得元ごとの再起動時の保留範囲。
use crate::stop_during_orca::{ALPHA, BETA, clocked_orca, seed_retry};
use crate::support::{RepoSpec, World, env, repo};
use serde_json::json;
use std::fs;
use worksteal_domain::TimestampSecs;
use worksteal_runtime::{OrcaCliAdapter, PortBundle, RuntimeEnvelope, RuntimeInput, SyncDriver, TimerInput};
#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstStart {
  Confirmed,
  Unconfirmed,
  Direct,
  DirectAtRestart,
  Located,
  Legacy,
}

#[test]
fn sc_035_same_deadline_waits_for_the_unconfirmed_start() {
  same_deadline(FirstStart::Unconfirmed);
}

#[test]
fn sc_035_direct_gate_receipt_allows_an_unrelated_ungated_launch() {
  same_deadline(FirstStart::Direct);
}

#[test]
fn simultaneous_confirmed_launches_are_both_delivered() {
  same_deadline(FirstStart::Confirmed);
}

#[test]
fn sc_035_direct_gate_receipt_allows_an_ungated_launch_after_restart() {
  same_deadline(FirstStart::DirectAtRestart);
}

#[test]
fn sc_035_a_located_dispatch_blocks_all_starts_until_recorded_after_restart() {
  same_deadline(FirstStart::Located);
}

#[test]
fn a_gate_receipt_with_unknown_provenance_blocks_all_starts_after_restart() {
  same_deadline(FirstStart::Legacy);
}

fn same_deadline(first: FirstStart) {
  use crate::support::healthy_budget;
  use worksteal_runtime::{ReadOnlySnapshot, StartupOutcome};

  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::new(BETA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  seed_retry(&mut world, BETA, 78);
  world.core = None;
  let db = world.db_path();
  let raw = world.raw();
  let due = i64::try_from(world.now).unwrap();
  let scheduled = raw
    .execute(
      "UPDATE outbox_entries SET attempt=CASE repo_id WHEN ?1 THEN 9 ELSE 1 END, next_at=?2
     WHERE effect_type='SpawnWorker' AND status='failed_retry'",
      rusqlite::params![ALPHA, due],
    )
    .unwrap();
  assert_eq!(scheduled, 2);
  let shell = ReadOnlySnapshot::load(&db).unwrap().1;
  let [alpha, beta] = shell.outbox.as_slice() else { panic!("two due launches") };
  for (row, name, attempt) in [(alpha, ALPHA, 9), (beta, BETA, 1)] {
    let state = worksteal_runtime::OutboxStatus::FailedRetry { attempt, next_at: TimestampSecs::new(world.now) };
    assert_eq!((&row.repo, row.status), (&repo(name), state));
  }
  let marker = OrcaCliAdapter::idempotency_marker(&alpha.key);
  let root = world.dir.path();
  fs::write(
    root.join("listing"),
    json!({"runId":"run_clock","count":1,"tasks":[{"id":"old","title":marker}]}).to_string(),
  )
  .unwrap();
  fs::write(root.join("clock"), "0\n").unwrap();
  match first {
    | FirstStart::Unconfirmed | FirstStart::Located => {
      fs::write(root.join("lose"), "").unwrap();
      fs::write(root.join("hidden"), "").unwrap();
    },
    | FirstStart::Direct | FirstStart::DirectAtRestart | FirstStart::Legacy => {
      fs::write(root.join("gate-down"), "").unwrap()
    },
    | FirstStart::Confirmed => {},
  }
  let config = world.config_path();
  let boot = || StartupOutcome::boot(&config, &env(), healthy_budget()).unwrap();
  let driver = SyncDriver::new(config.clone(), env());
  let mut orca = clocked_orca(root);
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let receipt = |repository: &str| -> (String, u32, Option<String>, Option<String>) {
    raw
      .query_row(
        "SELECT o.status, o.attempt, o.last_error_code, d.dispatch_id
       FROM outbox_entries o JOIN worker_dispatches d USING (repo_id,task_key,epoch)
       WHERE o.effect_type='SpawnWorker' AND o.repo_id=?1",
        [repository],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
      )
      .unwrap()
  };
  let next_at = || -> u64 {
    let due: i64 = raw
      .query_row("SELECT next_at FROM outbox_entries WHERE idempotency_key=?1", [alpha.key.as_str()], |r| r.get(0))
      .unwrap();
    u64::try_from(due).unwrap()
  };
  let starts = || fs::read_to_string(root.join("starts")).unwrap();
  let calls = || fs::read_to_string(root.join("calls")).unwrap();
  let mut core = boot();
  let initial = RuntimeEnvelope { now: TimestampSecs::new(world.now), input: RuntimeInput::Restarted };
  let stop_after_first = matches!(first, FirstStart::DirectAtRestart | FirstStart::Legacy);
  let report =
    driver.drive_until(&mut core, &mut ports, initial, &mut || stop_after_first && root.join("starts").exists());
  assert!(report.fatal.is_none() && report.interrupted == stop_after_first, "{report:?}");
  let drive = |core: &mut _, ports: &mut _, now, input| {
    let report = driver.drive(core, ports, RuntimeEnvelope { now: TimestampSecs::new(now), input });
    assert!(report.fatal.is_none() && !report.interrupted, "{report:?}");
  };
  let held_beta = || {
    assert_eq!(starts(), "alpha\n", "alpha={:?} beta={:?} calls={:?}", receipt(ALPHA), receipt(BETA), calls());
    assert_eq!(receipt(BETA), ("failed_retry".into(), 1, Some("Unavailable".into()), None));
  };
  let check_alpha = |code: &str, id: Option<&str>| {
    assert_eq!(receipt(ALPHA), ("failed_retry".into(), 10, Some(code.into()), id.map(str::to_owned)));
  };
  match first {
    | FirstStart::Unconfirmed | FirstStart::Located => {
      held_beta();
      check_alpha("OrcaStartUnconfirmed", None);
      assert_eq!(calls(), "list\nstart\nlist\n");
      drive(&mut core, &mut ports, next_at(), RuntimeInput::Timer(TimerInput::OutboxDue));
      held_beta();
      fs::remove_file(root.join("hidden")).unwrap();
      if first == FirstStart::Located {
        fs::write(root.join("gate-down"), "").unwrap();
        drive(&mut core, &mut ports, next_at(), RuntimeInput::Timer(TimerInput::OutboxDue));
        check_alpha("GateRecordPendingLocated", Some("ctx_clock"));
        held_beta();
        drop(core);
        restart_daemon(boot(), &driver, &mut ports, world.now + 1);
        core = boot();
        held_beta();
        fs::remove_file(root.join("gate-down")).unwrap();
      }
      drive(&mut core, &mut ports, next_at(), RuntimeInput::Timer(TimerInput::OutboxDue));
    },
    | FirstStart::Direct | FirstStart::DirectAtRestart | FirstStart::Legacy => {
      check_alpha("GateRecordPendingDirect", Some("ctx_clock"));
      if stop_after_first {
        held_beta();
        drop(core);
        if first == FirstStart::Legacy {
          raw
            .execute(
              "UPDATE outbox_entries SET last_error_code='GateRecordStartFailed' WHERE idempotency_key=?1",
              [alpha.key.as_str()],
            )
            .unwrap();
        }
        restart_daemon(boot(), &driver, &mut ports, world.now + 1);
        core = boot();
      }
      if first == FirstStart::Legacy {
        held_beta();
      } else {
        assert_eq!(starts(), "alpha\nbeta\n");
        assert_eq!(receipt(BETA).0, "delivered");
      }
      fs::remove_file(root.join("gate-down")).unwrap();
      drive(&mut core, &mut ports, next_at(), RuntimeInput::Timer(TimerInput::OutboxDue));
    },
    | FirstStart::Confirmed => {},
  }
  let expected_calls = match first {
    | FirstStart::Confirmed => "list\nstart\nrecord\nlist\nstart\n",
    | FirstStart::Direct | FirstStart::DirectAtRestart => "list\nstart\nrecord-failed\nlist\nstart\nrecord\n",
    | FirstStart::Legacy => "list\nstart\nrecord-failed\nrecord\nlist\nstart\n",
    | FirstStart::Located => "list\nstart\nlist\nlist\nlist\nworkers\nrecord-failed\nrecord\nlist\nstart\n",
    | FirstStart::Unconfirmed => "list\nstart\nlist\nlist\nlist\nworkers\nrecord\nlist\nstart\n",
  };
  let assert_completed = || {
    assert_eq!(calls(), expected_calls);
    assert_eq!(starts(), "alpha\nbeta\n");
    for (repository, attempt, dispatch) in [(ALPHA, 10, "ctx_clock"), (BETA, 2, "ctx_sibling")] {
      let (status, used, _, id) = receipt(repository);
      assert_eq!((status.as_str(), used, id.as_deref()), ("delivered", attempt, Some(dispatch)));
    }
  };
  assert_completed();
  drop(core);
  restart_daemon(boot(), &driver, &mut ports, world.now + 1000);
  assert_completed();
  assert!(ReadOnlySnapshot::load(&db).unwrap().1.outbox.is_empty());
}

/// 本番のデーモンループが新しい核で Restarted と初回の巡回を処理し、閉じた受信口で停止する。
fn restart_daemon(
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

/// 正常応答の証拠があっても、同じタスクの次世代と別プールのゲート対象は保留する。
#[test]
fn sc_035_direct_receipt_holds_a_new_epoch_of_the_same_task_and_a_gated_sibling() {
  use crate::support::healthy_budget;
  use worksteal_runtime::StartupOutcome;
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::new(BETA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  seed_retry(&mut world, BETA, 78);
  world.core = None;
  let db_path = world.db_path();
  let db = world.raw();
  db.execute("UPDATE outbox_entries SET next_at=0 WHERE effect_type='SpawnWorker'", []).unwrap();
  let config = world.config_path();
  let root = world.dir.path();
  fs::write(root.join("clock"), "0\n").unwrap();
  fs::write(root.join("gate-down"), "").unwrap();
  let driver = SyncDriver::new(config.clone(), env());
  let boot = || StartupOutcome::boot(&config, &env(), healthy_budget()).unwrap();
  let mut core = boot();
  let mut orca = clocked_orca(root);
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let envelope = |now, input| RuntimeEnvelope { now: TimestampSecs::new(now), input };
  let halted = driver.drive_until(&mut core, &mut ports, envelope(world.now, RuntimeInput::Restarted), &mut || {
    root.join("starts").exists()
  });
  assert!(halted.interrupted && halted.fatal.is_none());
  drop(core);

  // 後続の alpha は非ゲート、beta はゲート対象として再開する。
  let yaml = crate::support::config_yaml(&db_path, &[RepoSpec::new(ALPHA, 1), RepoSpec::claude(BETA, 1)], true);
  fs::write(&config, yaml).unwrap();
  // 復元する実 DB に、有効な次世代リース付きの非ゲート配送と、ゲート対象の未完了配送を用意する。
  let tx = db.unchecked_transaction().unwrap();
  tx.execute("UPDATE scheduler_meta SET next_epoch=4", []).unwrap();
  tx.execute("UPDATE leases SET epoch=3 WHERE repo_id=?1", [ALPHA]).unwrap();
  tx.execute("INSERT INTO outbox_entries(idempotency_key,commit_seq,effect_index,repo_id,task_key,epoch,effect_type,payload_json,status,attempt,created_at)
    SELECT 'spawn:'||repo_id||':'||task_key||':3',commit_seq,(SELECT MAX(effect_index)+1 FROM outbox_entries),repo_id,task_key,3,effect_type,
      json_set(payload_json,'$.epoch',3,'$.record_start',json('false')),'pending',0,created_at FROM outbox_entries WHERE repo_id=?1 AND effect_type='SpawnWorker'",[ALPHA]).unwrap();
  tx.execute("UPDATE outbox_entries SET payload_json=json_set(payload_json,'$.record_start',json('true')) WHERE repo_id=?1 AND effect_type='SpawnWorker'",[BETA]).unwrap();
  tx.commit().unwrap();
  let drive = |core: &mut _, ports: &mut _, now, input| {
    let report = driver.drive(core, ports, envelope(now, input));
    assert!(report.fatal.is_none(), "{report:?}");
  };
  restart_daemon(boot(), &driver, &mut ports, world.now + 1);
  let mut core = boot();
  let status = |repo, epoch| -> (String, u32) {
    db.query_row(
      "SELECT status,attempt FROM outbox_entries WHERE repo_id=?1 AND epoch=?2 AND effect_type='SpawnWorker'",
      rusqlite::params![repo, epoch],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
  };
  assert_eq!(status(ALPHA, 3), ("pending".into(), 0));
  assert_eq!(status(BETA, 2), ("failed_retry".into(), 1));
  assert_eq!(fs::read_to_string(root.join("starts")).unwrap(), "alpha\n");
  fs::remove_file(root.join("gate-down")).unwrap();
  drive(&mut core, &mut ports, world.now + 1000, RuntimeInput::Timer(TimerInput::OutboxDue));
  assert_eq!(status(ALPHA, 1), ("delivered".into(), 2));
  assert_eq!(status(ALPHA, 3), ("delivered".into(), 1));
  assert_eq!(status(BETA, 2), ("delivered".into(), 2));
}
