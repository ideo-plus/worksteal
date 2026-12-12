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
  orchestration:worker-start) verb=start; seconds=59; result='{"dispatchId":"ctx_clock"}'; if [ -f sibling ]; then result='{"dispatchId":"ctx_sibling"}'; fi; if [ -f lose ]; then touch marked; result='{}'; fi ;;
  orchestration:worker-list) verb=workers; seconds=1; result='{"workers":[{"taskId":"old","dispatchId":"ctx_clock"}],"page":{"hasMore":false}}' ;;
  record-start:*) verb=record; seconds=29; result='{}' ;;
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
  use worksteal_runtime::{PortError, PortErrorKind, StartupOutcome};

  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::new(BETA, 1)], true);
  world.enqueue(ALPHA, &[77]);
  world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "fixture"));
  world.timer(TimerInput::ScheduleRound);
  if lose {
    world.enqueue(BETA, &[78]);
    world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "another pending launch"));
    world.timer(TimerInput::ScheduleRound);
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
    fs::write(root.join("sibling"), "").unwrap();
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
