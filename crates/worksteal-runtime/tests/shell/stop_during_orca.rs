//! 実 Orca アダプタの照合・起動・ゲート記録と SQLite の確定を同じ配送で通す。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::support::{RepoSpec, World, env, repo};
use serde_json::json;
use worksteal_domain::TimestampSecs;
use worksteal_runtime::{
  AbsoluteProgram, ChildWorktreeLayout, OrcaCaller, OrcaCliAdapter, PortBundle, RepoDisplayNames, RuntimeEnvelope,
  RuntimeInput, StartGateClient, SyncDriver, TimerInput, WorktreePath,
};

const ALPHA: &str = "acme/alpha";
const BETA: &str = "acme/beta";

fn program(root: &Path) -> AbsoluteProgram {
  let script = r#"#!/bin/sh
cd '@ROOT@' || exit 1
case "$1:$2" in
  check:*) echo 'OK: 0/8'; exit 0 ;;
  orchestration:task-list) verb=list; seconds=59; result='{"runId":"run_clock","count":0,"tasks":[]}'; if [ -f marked ] && [ ! -f hidden ]; then result=$(cat listing); fi ;;
  orchestration:worker-start) verb=start; seconds=59; result='{"dispatchId":"ctx_clock"}'; case "$*" in
    *' worksteal acme/beta '*) echo beta >> starts; result='{"dispatchId":"ctx_sibling"}' ;;
    *' worksteal acme/alpha '*) echo alpha >> starts; if [ -f lose ]; then touch marked; result='{}'; fi ;;
    *) exit 2 ;;
  esac ;;
  orchestration:worker-list) verb=workers; seconds=1; result='{"workers":[{"taskId":"old","dispatchId":"ctx_clock"}],"page":{"hasMore":false}}' ;;
  record-start:*) if [ -f gate-down ]; then echo record-failed >> calls; exit 1; fi; verb=record; seconds=29; result='{}' ;;
  *) exit 1 ;;
esac
read -r now < clock || exit 1
echo "$((now + seconds))" > clock
echo "$verb" >> calls
printf '{"ok":true,"result":%s}\n' "$result"
"#;
  let path = root.join("fake-orca");
  fs::write(&path, script.replace("@ROOT@", &root.display().to_string())).expect("script");
  fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("mode");
  AbsoluteProgram::new(&path).expect("program")
}

fn stop_at(second: u64, expected: &[&str]) {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  world.enqueue(ALPHA, &[11]);
  let root = world.dir.path();
  let clock = root.join("clock");
  fs::write(&clock, "0\n").expect("clock");
  let read_clock = || fs::read_to_string(&clock).expect("clock").trim().parse::<u64>().expect("seconds");
  let fake = program(root);
  let mut orca = adapter(root, fake);
  let driver = SyncDriver::new(world.config_path(), env());
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let report = driver.drive_until(
    world.core.as_mut().expect("core"),
    &mut ports,
    RuntimeEnvelope { now: TimestampSecs::new(world.now), input: RuntimeInput::Timer(TimerInput::ScheduleRound) },
    &mut || read_clock() >= second,
  );
  assert!(report.fatal.is_none(), "{report:?}");
  let calls = fs::read_to_string(root.join("calls")).expect("calls");
  assert_eq!(calls.lines().collect::<Vec<_>>(), expected, "simulated clock: {}", read_clock());
  let (_, shell) = worksteal_runtime::ReadOnlySnapshot::load(&world.db_path()).expect("durable snapshot");
  let [owner] = shell.dispatches.as_slice() else { panic!("one attempted delivery") };
  if expected.contains(&"start") {
    assert_eq!(owner.dispatch.as_ref().expect("durable dispatch").as_str(), "ctx_clock");
    assert!(owner.worktree.is_some() && !shell.outbox.iter().any(|o| o.is_launch()));
    assert_eq!(read_clock(), 147);
    // 起動直後の停止から起動応答・ゲート記録までの残時間に SQLite の最大待ちを続ける。
    let finish = read_clock() + 60;
    assert!(finish - second < worksteal_runtime::ShutdownPlan::LAUNCHD_EXIT_TIMEOUT_SECS);
  } else {
    assert!(owner.dispatch.is_none() && shell.outbox.iter().any(|o| o.is_launch()));
    assert_eq!(read_clock(), 59);
  }
}

#[test]
fn sc_035_stop_during_task_list_skips_worker_start() {
  stop_at(1, &["list"]);
}

#[test]
fn sc_035_stop_during_worker_start_settles_the_gate_and_dispatch_within_the_plist_grace() {
  stop_at(60, &["list", "start", "record"]);
}

fn adapter(root: &Path, fake: AbsoluteProgram) -> OrcaCliAdapter {
  let caller = OrcaCaller::new(fake.clone(), "test", Vec::new()).expect("caller").with_run("run_clock").expect("run");
  let names = RepoDisplayNames::parse(&json!({"repos":[{"id":"id","displayName":"alpha"}]})).expect("repos");
  let gate = StartGateClient::new(fake, Vec::new()).with_repo(repo(ALPHA), "id", &names);
  let tree = WorktreePath::parse(&root.join("worktrees")).expect("child root");
  let layout = ChildWorktreeLayout::new(tree.clone(), tree, "ws").expect("layout");
  OrcaCliAdapter::new(caller, gate, "claude")
    .expect("adapter")
    .with_repo(repo(ALPHA), layout.clone())
    .with_repo(repo(BETA), layout)
}

#[test]
fn sc_035_final_attempt_interrupted_before_start_preserves_the_mark_and_attempt() {
  final_attempt(false);
}

#[test]
fn sc_035_final_attempt_with_lost_response_reconciles_before_another_start() {
  final_attempt(true);
}

fn final_attempt(lose: bool) {
  use crate::support::healthy_budget;
  use worksteal_runtime::StartupOutcome;

  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::new(BETA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  if lose {
    seed_retry(&mut world, BETA, 78);
    assert_eq!(
      world
        .raw()
        .execute(
          "UPDATE outbox_entries SET next_at=?1 WHERE repo_id=?2 AND effect_type='SpawnWorker'",
          rusqlite::params![i64::try_from(world.now + 1).unwrap(), BETA]
        )
        .unwrap(),
      1
    );
  }
  world.core = None;
  assert_eq!(
    world
      .raw()
      .execute("UPDATE outbox_entries SET attempt=9,next_at=0 WHERE effect_type='SpawnWorker' AND repo_id=?1", [ALPHA])
      .unwrap(),
    1
  );
  let (_, shell) = worksteal_runtime::ReadOnlySnapshot::load(&world.db_path()).unwrap();
  let row = shell.outbox.iter().find(|o| o.is_launch()).unwrap();
  let marker = OrcaCliAdapter::idempotency_marker(&row.key);
  let root = world.dir.path().to_owned();
  fs::write(
    root.join("listing"),
    json!({"runId":"run_clock","count":1,"tasks":[{"id":"old","title":marker}]}).to_string(),
  )
  .unwrap();
  fs::write(root.join(if lose { "lose" } else { "marked" }), "").unwrap();
  fs::write(root.join("clock"), "0\n").unwrap();
  let mut orca = adapter(&root, program(&root));
  let driver = SyncDriver::new(world.config_path(), env());
  let config = world.config_path();
  let now = TimestampSecs::new(world.now);
  let envelope = || RuntimeEnvelope { now, input: RuntimeInput::Restarted };
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let mut core = StartupOutcome::boot(&config, &env(), healthy_budget()).unwrap();
  let report = driver.drive_until(&mut core, &mut ports, envelope(), &mut || {
    fs::read_to_string(root.join("clock")).unwrap().trim().parse::<u64>().unwrap() >= if lose { 60 } else { 1 }
  });
  assert!(report.interrupted && report.fatal.is_none(), "{report:?}");
  drop(core);
  let db = root.join("state/worksteal.db");
  let before = worksteal_runtime::ReadOnlySnapshot::load(&db).unwrap().1;
  let open = before.outbox.iter().find(|o| o.is_launch());
  let mut core = StartupOutcome::boot(&config, &env(), healthy_budget()).unwrap();
  let state: (String, i64) = rusqlite::Connection::open(&db)
    .unwrap()
    .query_row(
      "SELECT status, attempt FROM outbox_entries WHERE effect_type='SpawnWorker' AND repo_id=?1",
      [ALPHA],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap();
  if lose {
    // 別の配送も期限を迎えたが、最終試行の印はまだ一覧に見えない。
    fs::write(root.join("hidden"), "").unwrap();
    fs::remove_file(root.join("lose")).unwrap();
    let pending = driver.drive(
      &mut core,
      &mut ports,
      RuntimeEnvelope { now: TimestampSecs::new(now.get() + 1), input: RuntimeInput::Restarted },
    );
    assert!(pending.fatal.is_none(), "{pending:?}");
    assert_eq!(fs::read_to_string(root.join("calls")).unwrap(), "list\nstart\nlist\n");
    let persisted = worksteal_runtime::ReadOnlySnapshot::load(&db).unwrap().1;
    assert!(persisted.outbox.iter().any(|r| r.repo == repo(ALPHA) && r.start_unconfirmed && r.attempts == 10));
    assert!(persisted.outbox.iter().any(|r| r.repo == repo(BETA) && r.is_launch() && r.attempts == 1));
    fs::remove_file(root.join("hidden")).unwrap();
  }
  let report = driver.drive(
    &mut core,
    &mut ports,
    RuntimeEnvelope { now: TimestampSecs::new(now.get() + 2), input: RuntimeInput::Restarted },
  );
  assert!(report.fatal.is_none(), "{report:?}");
  let calls = fs::read_to_string(root.join("calls")).unwrap();
  let expected =
    if lose { "list\nstart\nlist\nlist\nworkers\nrecord\nlist\nstart\n" } else { "list\nlist\nworkers\nrecord\n" };
  assert_eq!(calls, expected, "before restart: {state:?}");
  assert_eq!(open.map(|o| o.attempts), Some(if lose { 10 } else { 9 }));
  let stored = worksteal_runtime::ReadOnlySnapshot::load(&db).unwrap().1;
  assert_eq!(stored.dispatches[0].dispatch.as_ref().unwrap().as_str(), "ctx_clock");
  if lose {
    assert!(
      stored
        .dispatches
        .iter()
        .any(|d| d.repo == repo(BETA) && d.dispatch.as_ref().is_some_and(|id| id.as_str() == "ctx_sibling"))
    );
  }
  assert!(!stored.outbox.iter().any(|o| o.is_launch()));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstStart {
  Confirmed,
  Unconfirmed,
  GatePending,
}

#[test]
fn sc_035_same_deadline_waits_for_the_unconfirmed_start() {
  same_deadline(FirstStart::Unconfirmed);
}

#[test]
fn sc_035_same_deadline_waits_for_the_gate_receipt() {
  same_deadline(FirstStart::GatePending);
}

#[test]
fn simultaneous_confirmed_launches_are_both_delivered() {
  same_deadline(FirstStart::Confirmed);
}

fn seed_retry(world: &mut World, repository: &str, issue: u64) {
  world.enqueue(repository, &[issue]);
  world
    .orca
    .fail_next_start(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "fixture"));
  world.timer(TimerInput::ScheduleRound);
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
    | FirstStart::Unconfirmed => {
      fs::write(root.join("lose"), "").unwrap();
      fs::write(root.join("hidden"), "").unwrap();
    },
    | FirstStart::GatePending => fs::write(root.join("gate-down"), "").unwrap(),
    | FirstStart::Confirmed => {},
  }
  let config = world.config_path();
  let boot = || StartupOutcome::boot(&config, &env(), healthy_budget()).unwrap();
  let driver = SyncDriver::new(config.clone(), env());
  let mut orca = adapter(root, program(root));
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let mut drive = |core: &mut _, now, input| {
    let report = driver.drive(core, &mut ports, RuntimeEnvelope { now: TimestampSecs::new(now), input });
    assert!(!report.interrupted && report.fatal.is_none(), "{report:?}");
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
  drive(&mut core, world.now, RuntimeInput::Restarted);
  if first != FirstStart::Confirmed {
    let expected_code = if first == FirstStart::Unconfirmed { "OrcaStartUnconfirmed" } else { "GateRecordStartFailed" };
    assert_eq!(
      receipt(ALPHA),
      (
        "failed_retry".into(),
        10,
        Some(expected_code.into()),
        (first == FirstStart::GatePending).then(|| "ctx_clock".into())
      )
    );
    assert_eq!(
      starts(),
      "alpha\n",
      "alpha={:?} beta={:?} calls={:?} clock={:?}",
      receipt(ALPHA),
      receipt(BETA),
      calls(),
      fs::read_to_string(root.join("clock")).unwrap()
    );
    assert_eq!(receipt(BETA), ("failed_retry".into(), 1, Some("Unavailable".into()), None));
    if first == FirstStart::Unconfirmed {
      assert_eq!(calls(), "list\nstart\nlist\n");
      drive(&mut core, next_at(), RuntimeInput::Timer(TimerInput::OutboxDue));
      assert_eq!(starts(), "alpha\n");
      fs::remove_file(root.join("hidden")).unwrap();
    } else {
      fs::remove_file(root.join("gate-down")).unwrap();
    }
    drive(&mut core, next_at(), RuntimeInput::Timer(TimerInput::OutboxDue));
  }
  let expected_calls = match first {
    | FirstStart::Confirmed => "list\nstart\nrecord\nlist\nstart\n",
    | FirstStart::GatePending => "list\nstart\nrecord-failed\nrecord\nlist\nstart\n",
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
  let mut restarted = boot();
  drive(&mut restarted, world.now + 1000, RuntimeInput::Restarted);
  assert_completed();
  assert!(ReadOnlySnapshot::load(&db).unwrap().1.outbox.is_empty());
}
