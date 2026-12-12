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

fn program(root: &Path) -> AbsoluteProgram {
  let script = r#"#!/bin/sh
cd '@ROOT@' || exit 1
case "$1:$2" in
  check:*) echo 'OK: 0/8'; exit 0 ;;
  orchestration:task-list) verb=list; seconds=59; result='{"runId":"run_clock","count":0,"tasks":[]}' ;;
  orchestration:worker-start) verb=start; seconds=59; result='{"dispatchId":"ctx_clock"}' ;;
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
  let caller = OrcaCaller::new(fake.clone(), "test", Vec::new()).expect("caller").with_run("run_clock").expect("run");
  let names = RepoDisplayNames::parse(&json!({"repos":[{"id":"id","displayName":"alpha"}]})).expect("repos");
  let gate = StartGateClient::new(fake, Vec::new()).with_repo(repo(ALPHA), "id", &names);
  let tree = WorktreePath::parse(&root.join("worktrees")).expect("child root");
  let layout = ChildWorktreeLayout::new(tree.clone(), tree, "ws").expect("layout");
  let mut orca = OrcaCliAdapter::new(caller, gate, "claude").expect("adapter").with_repo(repo(ALPHA), layout);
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
