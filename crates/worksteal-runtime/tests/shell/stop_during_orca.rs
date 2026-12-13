//! 実 Orca アダプタの照合・起動・ゲート記録と SQLite の確定を同じ配送で通す。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::support::{RepoSpec, World, env, repo};
use serde_json::json;
use worksteal_domain::TimestampSecs;
use worksteal_runtime::{
  AbsoluteProgram, ChildWorktreeLayout, OrcaCaller, OrcaCliAdapter, PortBundle, RepoDisplayNames, RuntimeInput,
  StartGateClient, SyncDriver, TimerInput, WorktreePath,
};

pub(super) const ALPHA: &str = "acme/alpha";
pub(super) const BETA: &str = "acme/beta";

fn program(root: &Path) -> AbsoluteProgram {
  let script = r#"#!/bin/sh
cd '@ROOT@' || exit 1
case "$1:$2" in
  check:*) echo 'OK: 0/8'; exit 0 ;;
  orchestration:task-list) verb=list; seconds=59; result='{"runId":"run_clock","count":0,"tasks":[]}'; if [ -f marked ] && [ ! -f hidden ]; then result=$(cat listing); fi; case "$*" in *--run=run_old*) result=$(cat old-listing) ;; esac ;;
  orchestration:worker-stop) [ "$3" = "--dispatch=ctx_clock" ] || exit 1; verb=stop; seconds=1; result='{}' ;;
  orchestration:worker-start)
    for arg do case "$arg" in --task-title=*) echo "${arg#--task-title=}" >> start-titles ;; esac; done
    verb=start; seconds=59; result='{"dispatchId":"ctx_clock"}'; case "$*" in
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
if [ "$verb" = workers ] && [ -f workers-down ]; then exit 1; fi
if [ "$verb" = start ] && [ -f ambiguous-reply ]; then printf '{"ok":false,"error":{"code":"outcome_unknown"}}\n'; exit 1; fi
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
  let mut orca = clocked_orca(root);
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
    &worksteal_runtime::FakeClock::new(TimestampSecs::new(world.now)),
    RuntimeInput::Timer(TimerInput::ScheduleRound),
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

pub(super) fn clocked_orca(root: &Path) -> OrcaCliAdapter {
  let fake = program(root);
  let caller = OrcaCaller::new(fake.clone(), "test", Vec::new()).expect("caller").with_run("run_clock").expect("run");
  let names =
    RepoDisplayNames::parse(&json!({"repos":[{"id":"id","displayName":"alpha"},{"id":"b","displayName":"beta"}]}))
      .expect("repos");
  let gate =
    StartGateClient::new(fake, Vec::new()).with_repo(repo(ALPHA), "id", &names).with_repo(repo(BETA), "b", &names);
  let tree = WorktreePath::parse(&root.join("worktrees")).expect("child root");
  let layout = ChildWorktreeLayout::new(tree.clone(), tree, "ws").expect("layout");
  OrcaCliAdapter::new(caller, gate, "claude")
    .expect("adapter")
    .with_repo(repo(ALPHA), layout.clone())
    .with_repo(repo(BETA), layout)
}

#[test]
fn sc_035_final_attempt_interrupted_before_start_preserves_the_mark_and_attempt() {
  final_attempt(StopDuring::TaskList);
}

#[test]
fn sc_035_final_attempt_with_lost_response_reconciles_before_another_start() {
  final_attempt(StopDuring::WorkerStart);
}

#[test]
fn review43_negative_envelope_on_final_send_preserves_sibling_barrier() {
  final_attempt(StopDuring::UnknownEnvelope);
}

#[test]
fn sc_035_stop_during_failed_worker_list_preserves_the_last_attempt() {
  final_attempt(StopDuring::FailedWorkerList);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopDuring {
  TaskList,
  FailedWorkerList,
  WorkerStart,
  UnknownEnvelope,
}

fn final_attempt(stage: StopDuring) {
  let lose = matches!(stage, StopDuring::WorkerStart | StopDuring::UnknownEnvelope);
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
  if stage == StopDuring::FailedWorkerList {
    fs::write(root.join("workers-down"), "").unwrap();
  }
  fs::write(root.join(if lose { "lose" } else { "marked" }), "").unwrap();
  if stage == StopDuring::UnknownEnvelope {
    fs::write(root.join("ambiguous-reply"), "").unwrap();
  }
  fs::write(root.join("clock"), "0\n").unwrap();
  let mut orca = clocked_orca(&root);
  let driver = SyncDriver::new(world.config_path(), env());
  let config = world.config_path();
  let now = TimestampSecs::new(world.now);
  let clock = worksteal_runtime::FakeClock::new(now);
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let mut core = StartupOutcome::boot(&config, &env(), healthy_budget()).unwrap();
  let report = driver.drive_until(&mut core, &mut ports, &clock, RuntimeInput::Restarted, &mut || {
    fs::read_to_string(root.join("clock")).unwrap().trim().parse::<u64>().unwrap()
      >= if stage == StopDuring::TaskList { 1 } else { 60 }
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
  if stage == StopDuring::FailedWorkerList {
    assert_eq!(state, ("failed_retry".into(), 9), "{}", fs::read_to_string(root.join("calls")).unwrap());
    fs::remove_file(root.join("workers-down")).unwrap();
  }
  if lose {
    // 別の配送も期限を迎えたが、最終試行の印はまだ一覧に見えない。
    fs::write(root.join("hidden"), "").unwrap();
    fs::remove_file(root.join("lose")).unwrap();
    if stage == StopDuring::UnknownEnvelope {
      fs::remove_file(root.join("ambiguous-reply")).unwrap();
    }
    let pending = driver.drive(
      &mut core,
      &mut ports,
      &worksteal_runtime::FakeClock::new(TimestampSecs::new(now.get() + 1)),
      RuntimeInput::Restarted,
    );
    assert!(pending.fatal.is_none(), "{pending:?}");
    assert_eq!(fs::read_to_string(root.join("calls")).unwrap(), "list\nstart\nlist\n");
    let persisted = worksteal_runtime::ReadOnlySnapshot::load(&db).unwrap().1;
    assert!(persisted.outbox.iter().any(|r| r.repo == repo(ALPHA) && r.start_unconfirmed() && r.attempts == 10));
    assert!(persisted.outbox.iter().any(|r| r.repo == repo(BETA) && r.is_launch() && r.attempts == 1));
    fs::remove_file(root.join("hidden")).unwrap();
  }
  let report = driver.drive(
    &mut core,
    &mut ports,
    &worksteal_runtime::FakeClock::new(TimestampSecs::new(now.get() + 2)),
    RuntimeInput::Restarted,
  );
  assert!(report.fatal.is_none(), "{report:?}");
  let calls = fs::read_to_string(root.join("calls")).unwrap();
  let expected = match stage {
    | StopDuring::WorkerStart | StopDuring::UnknownEnvelope => {
      "list\nstart\nlist\nlist\nworkers\nrecord\nlist\nstart\n"
    },
    | StopDuring::TaskList => "list\nlist\nworkers\nrecord\n",
    | StopDuring::FailedWorkerList => "list\nworkers\nlist\nworkers\nrecord\n",
  };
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

pub(super) fn seed_retry(world: &mut World, repository: &str, issue: u64) {
  world.enqueue(repository, &[issue]);
  world
    .orca
    .fail_next_start(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "fixture"));
  world.timer(TimerInput::ScheduleRound);
}

#[test]
fn sc_014_a_run_switch_stops_the_unidentified_worker_in_its_original_run() {
  use worksteal_domain::{RequestedAction, RestrictedAction};
  use worksteal_runtime::{ControlInput, SqliteStore, TaskControl};

  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let mut store = SqliteStore::open(&world.db_path(), 1000).unwrap();
  store.bind_orca_run("run_old").unwrap();
  world.boot();
  let task = world.enqueue(ALPHA, &[70]);
  world.orca.fail_next_start(worksteal_runtime::PortError::new(
    worksteal_runtime::PortErrorKind::Unavailable,
    "dispatch unavailable",
  ));
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).unwrap();
  world.orca.set_lookup_unavailable(true);
  world.control(ControlInput::Task(TaskControl::RequestRestricted {
    repo: repo(ALPHA),
    task: task.clone(),
    action: RequestedAction::Restricted(RestrictedAction::ForcePush),
  }));
  world.advance(worksteal_runtime::RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox_status(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())), ["superseded"]);
  world.core = None;
  let config_hash = store.load_shell().unwrap().config_hash;
  assert!(!store.bind_orca_run("run_mid").unwrap().admits());
  store
    .acknowledge_orca_run(
      ("run_mid", &config_hash),
      TimestampSecs::new(world.now),
      |_, _, _| panic!("no open launch"),
      &mut |run, _, _| {
        assert_eq!(run, "run_old");
        Ok(worksteal_runtime::StopReconciliation::Identified(
          worksteal_runtime::DispatchId::parse("ctx_clock").unwrap(),
        ))
      },
    )
    .unwrap();
  assert!(!store.bind_orca_run("run_clock").unwrap().admits());
  store
    .acknowledge_orca_run(
      ("run_clock", &config_hash),
      TimestampSecs::new(world.now + 1),
      |_, _, _| panic!("no open launch"),
      &mut |_, _, _| panic!("stop already identified"),
    )
    .unwrap();
  let owner = store.load_shell().unwrap().dispatches.pop().unwrap();
  assert_eq!(owner.lookup_run.as_deref(), Some("run_old"));
  let key = worksteal_runtime::IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).unwrap();
  let root = world.dir.path().to_owned();
  fs::write(root.join("clock"), "0\n").unwrap();
  fs::write(
    root.join("old-listing"),
    json!({"runId":"run_old","count":1,"tasks":[{"id":"old","title":OrcaCliAdapter::idempotency_marker(&key)}]})
      .to_string(),
  )
  .unwrap();
  let mut orca = clocked_orca(&root);
  let config = world.config_path();
  let mut core = worksteal_runtime::StartupOutcome::boot(&config, &env(), crate::support::healthy_budget()).unwrap();
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let report = SyncDriver::new(config.clone(), env()).drive(
    &mut core,
    &mut ports,
    &worksteal_runtime::FakeClock::new(TimestampSecs::new(world.now + 3600)),
    RuntimeInput::Restarted,
  );
  assert!(report.fatal.is_none(), "{report:?}");
  let report = SyncDriver::new(config, env()).drive(
    &mut core,
    &mut ports,
    &worksteal_runtime::FakeClock::new(TimestampSecs::new(world.now + 3601)),
    RuntimeInput::Timer(TimerInput::OutboxDue),
  );
  assert!(report.fatal.is_none(), "{report:?}");
  assert_eq!(fs::read_to_string(root.join("calls")).unwrap(), "stop\n");
  assert_eq!(world.outbox_status(&format!("interrupt:{ALPHA}:{task}:{}", epoch.get())), ["delivered"]);
}

/// Issue #73 契約②：`worker-stop` が `stop_unknown` を返したら `worker-stop` を自動再送せず、
/// `worker-show` による終了確認監視＋担当 Orca Bot への 1 回通知へ切り替え、終了確認後のみ完了する。
#[test]
fn sc_035_stop_unknown_monitors_with_worker_show_without_repeating_worker_stop() {
  use worksteal_domain::{OrcaWorkerStatus, RequestedAction, RestrictedAction};
  use worksteal_runtime::{ControlInput, IdempotencyKey, LieutenantNotice, OrcaCall, OrcaStatusSample, TaskControl};

  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.boot();
  let task = world.enqueue(ALPHA, &[101]);
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("epoch");
  let spawn_key = IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).expect("key");
  let dispatch = world.orca.dispatch_for(&spawn_key).cloned().expect("dispatch");
  world.orca.set_status(dispatch.clone(), OrcaStatusSample::Known(OrcaWorkerStatus::Working));
  world
    .orca
    .fail_next_stop(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::StopUnknown, "stop_unknown"));

  world.control(ControlInput::Task(TaskControl::RequestRestricted {
    repo: repo(ALPHA),
    task: task.clone(),
    action: RequestedAction::Restricted(RestrictedAction::ForcePush),
  }));
  let stop_key = format!("interrupt:{ALPHA}:{task}:{}", epoch.get());
  assert_eq!(world.outbox_status(&stop_key), ["failed_retry"]);
  let stop_calls = |calls: &[OrcaCall]| calls.iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
  assert_eq!(stop_calls(world.orca.calls()), 1, "worker-stop was called once");
  let stop_notices = |messages: &[worksteal_runtime::LieutenantMessage]| {
    messages.iter().filter(|m| matches!(m.body, LieutenantNotice::StopUnconfirmed { .. })).count()
  };
  assert_eq!(stop_notices(world.notifier.delivered()), 1, "Orca Bot is notified exactly once on stop_unknown");

  // 次の配送期限でも worker-stop は再送せず、worker-show で生存を確認して待機を続ける。
  world.advance(worksteal_runtime::RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(stop_calls(world.orca.calls()), 1, "must NOT repeat worker-stop after stop_unknown");
  assert_eq!(world.outbox_status(&stop_key), ["failed_retry"]);

  // worker-show で終了（Completed/Errored）が確認できたら、worker-stop なしで完了へ収束する。
  world.orca.set_status(dispatch, OrcaStatusSample::Known(OrcaWorkerStatus::Completed));
  world.advance(worksteal_runtime::RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(stop_calls(world.orca.calls()), 1, "still 1 worker-stop call total");
  assert_eq!(world.outbox_status(&stop_key), ["delivered"]);
  assert_eq!(stop_notices(world.notifier.delivered()), 1, "no duplicate stop_unconfirmed notification");
  let notice = world
    .notifier
    .delivered()
    .iter()
    .find(|m| matches!(m.body, LieutenantNotice::StopUnconfirmed { .. }))
    .expect("stop_unconfirmed notice");
  assert_eq!(
    worksteal_runtime::LieutenantNotifier::subject(&notice.body),
    "worksteal: 旧担当の停止を確認できず終了監視へ切り替えました"
  );
}

#[test]
fn crash_while_worker_stop_in_flight_recovers_to_stop_unknown_without_resending_stop() {
  use worksteal_domain::{OrcaWorkerStatus, RequestedAction, RestrictedAction};
  use worksteal_runtime::{ControlInput, IdempotencyKey, LieutenantNotice, OrcaCall, OrcaStatusSample, TaskControl};

  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.boot();
  let task = world.enqueue(ALPHA, &[140]);
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("epoch");
  let spawn_key = IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).expect("key");
  let dispatch = world.orca.dispatch_for(&spawn_key).expect("dispatch").clone();
  world.orca.set_status(dispatch.clone(), OrcaStatusSample::Known(OrcaWorkerStatus::Working));

  // InterruptWorker を発行し、実 worker-stop 完了前にクラッシュした InFlight + OrcaStopMayHaveBeenSent 状態を再現する。
  world.orca.fail_next_stop(worksteal_runtime::PortError::new(worksteal_runtime::PortErrorKind::Unavailable, "tmp"));
  world.control(ControlInput::Task(TaskControl::RequestRestricted {
    repo: repo(ALPHA),
    task: task.clone(),
    action: RequestedAction::Restricted(RestrictedAction::ForcePush),
  }));
  let stop_key = format!("interrupt:{ALPHA}:{task}:{}", epoch.get());
  let db = rusqlite::Connection::open(world.db_path()).expect("open db");
  db.execute(
    "UPDATE outbox_entries SET status = 'in_flight', last_error_code = 'OrcaStopMayHaveBeenSent' WHERE idempotency_key = ?1",
    [&stop_key],
  )
  .expect("simulate crash in flight");
  drop(db);

  let stop_calls_before_crash = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();

  // 再起動で recover_in_flight が StopUnknown（worker-show 監視＋1 回通知）へ遷移し、worker-stop は再送しない。
  world.boot();
  let stop_calls_after_boot = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
  assert_eq!(stop_calls_after_boot, stop_calls_before_crash, "must NOT resend worker-stop after crash");
  let stop_notices =
    world.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::StopUnconfirmed { .. })).count();
  assert_eq!(stop_notices, 1, "must notify Orca Bot once on crash recovery into StopUnknown");
  assert_eq!(world.outbox_status(&stop_key), ["failed_retry"]);

  // worker-show で終了を確認したら worker-stop なしで完了へ収束する。
  world.orca.set_status(dispatch, OrcaStatusSample::Known(OrcaWorkerStatus::Completed));
  world.advance(worksteal_runtime::RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  let stop_calls_final = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
  assert_eq!(stop_calls_final, stop_calls_before_crash, "still 0 worker-stop resends");
  assert_eq!(world.outbox_status(&stop_key), ["delivered"]);
}

#[test]
fn start_held_preserves_prior_attempts_without_decrementing() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.boot();
  let task = world.enqueue(ALPHA, &[141]);
  let spawn_key = format!("spawn:{ALPHA}:{task}:1");
  // 初回起動を lookup held（Unconfirmed）で保留したとき attempt=0 のまま維持される。
  world.orca.set_lookup_unavailable(true);
  world.timer(TimerInput::ScheduleRound);
  let db = rusqlite::Connection::open(world.db_path()).expect("open db");
  // 過去の試行回数（attempt=2）が記録された行が StartHeld で保留されても減算されないことを確認する。
  db.execute(
    "UPDATE outbox_entries SET attempt = 2, last_error_code = 'PreparingLaunch', status = 'failed_retry', next_at = 0 WHERE idempotency_key = ?1",
    [&spawn_key],
  )
  .expect("seed attempt=2");
  drop(db);
  world.boot();
  world.advance(worksteal_runtime::RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  let db = rusqlite::Connection::open(world.db_path()).expect("open db");
  let attempt: i64 = db
    .query_row("SELECT attempt FROM outbox_entries WHERE idempotency_key = ?1", [&spawn_key], |r| r.get(0))
    .expect("read attempt");
  assert!(attempt >= 2, "StartHeld must never decrement prior attempt count (got {attempt})");
}

#[test]
fn same_run_located_stop_retries_past_three_consecutive_rejections_and_delivers_on_fourth() {
  use worksteal_domain::{RequestedAction, RestrictedAction};
  use worksteal_runtime::{
    ControlInput, IdempotencyKey, LieutenantNotice, OrcaCall, PortError, PortErrorKind, RetrySchedule, TaskControl,
  };

  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.boot();
  let task = world.enqueue(ALPHA, &[142]);
  world.orca.lose_next_start_response();
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("epoch");
  let spawn_key = IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).expect("key");
  let dispatch = world.orca.dispatch_for(&spawn_key).cloned().expect("started in orca");
  let stop_key = format!("interrupt:{ALPHA}:{task}:{}", epoch.get());

  // 1 回目〜3 回目の連続 Rejected でも DeadLetter に落ちず再試行を継続する。
  world.orca.fail_next_stop(PortError::new(PortErrorKind::Rejected, "refused-1"));
  world.control(ControlInput::Task(TaskControl::RequestRestricted {
    repo: repo(ALPHA),
    task: task.clone(),
    action: RequestedAction::Restricted(RestrictedAction::ForcePush),
  }));
  assert_eq!(world.outbox_status(&stop_key), ["failed_retry"]);

  for reason in ["refused-2", "refused-3"] {
    world.orca.fail_next_stop(PortError::new(PortErrorKind::Rejected, reason));
    world.advance(RetrySchedule::MAX_BACKOFF_SECS);
    world.timer(TimerInput::OutboxDue);
    assert_eq!(world.outbox_status(&stop_key), ["failed_retry"], "must not dead-letter on {reason}");
  }

  // 4 回目で成功し Delivered になる。
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox_status(&stop_key), ["delivered"]);
  assert!(world.orca.is_stopped(&dispatch));
  let stops = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
  assert_eq!(stops, 4);
  let retry_notices =
    world.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::StopRetryPending { .. })).count();
  assert_eq!(retry_notices, 1, "StopRetryPending notice is sent once and deduplicated");
}

#[test]
fn unidentified_stop_persists_located_dispatch_and_marker_before_calling_worker_stop() {
  use worksteal_domain::{OrcaWorkerStatus, RequestedAction, RestrictedAction};
  use worksteal_runtime::{
    ControlInput, DeliveryInput, DeliveryOutcome, IdempotencyKey, LieutenantNotice, OrcaCall, OrcaStatusSample,
    PortRequest, RetrySchedule, RuntimeEnvelope, RuntimeInput, TaskControl,
  };

  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.boot();
  let task = world.enqueue(ALPHA, &[143]);
  world.orca.lose_next_start_response();
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("epoch");
  let spawn_key = IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).expect("key");
  let dispatch = world.orca.dispatch_for(&spawn_key).cloned().expect("started in orca");
  world.orca.set_status(dispatch.clone(), OrcaStatusSample::Known(OrcaWorkerStatus::Working));

  // dispatch 未記録の InterruptWorker を発行し、lookup 結果 StopTargetLocated を RuntimeCore へ渡した時点で
  // worker-stop 呼び出しより前に SQLite へ dispatch_id と LocatedStopMayHaveBeenSent が永続化されていることを確認する。
  let stop_key = IdempotencyKey::parse(&format!("interrupt:{ALPHA}:{task}:{}", epoch.get())).expect("stop key");
  let core = world.core.as_mut().expect("core");
  let out1 = core.handle(RuntimeEnvelope {
    now: TimestampSecs::new(world.now),
    input: RuntimeInput::Control(ControlInput::Task(TaskControl::RequestRestricted {
      repo: repo(ALPHA),
      task: task.clone(),
      action: RequestedAction::Restricted(RestrictedAction::ForcePush),
    })),
  });
  assert!(out1.requests.iter().any(|r| matches!(r, PortRequest::Deliver { key, .. } if key == &stop_key)));

  let out2 = core.handle(RuntimeEnvelope {
    now: TimestampSecs::new(world.now),
    input: RuntimeInput::Delivery(DeliveryInput {
      key: stop_key.clone(),
      outcome: DeliveryOutcome::StopTargetLocated { dispatch: dispatch.clone() },
    }),
  });
  assert!(
    out2.requests.iter().any(|r| matches!(
      r,
      PortRequest::Deliver { key, payload }
        if key == &stop_key && matches!(payload.as_ref(), worksteal_runtime::OutboxPayload::Interrupt(o) if o.dispatch.as_ref() == Some(&dispatch))
    )),
    "must release known-dispatch Deliver request after persisting marker"
  );

  // worker-stop を実行中にクラッシュした想定（out2 の Deliver 結果を返さずに再起動）。
  let db = rusqlite::Connection::open(world.db_path()).expect("open db");
  let (status, error_code, stored_dispatch): (String, Option<String>, Option<String>) = db
    .query_row(
      "SELECT status, last_error_code, json_extract(payload_json, '$.dispatch_id') FROM outbox_entries WHERE idempotency_key = ?1",
      [stop_key.as_str()],
      |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .expect("read stop row");
  drop(db);
  assert_eq!(status, "in_flight");
  assert_eq!(error_code.as_deref(), Some("LocatedStopMayHaveBeenSent"));
  assert_eq!(stored_dispatch.as_deref(), Some(dispatch.as_str()));

  let stop_calls_before_crash = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
  world.boot();
  let stop_calls_after_boot = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
  assert_eq!(stop_calls_after_boot, stop_calls_before_crash, "must NOT resend worker-stop after crash");
  let stop_notices =
    world.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::StopUnconfirmed { .. })).count();
  assert_eq!(stop_notices, 1, "must notify Orca Bot once on crash recovery into StopUnknown");

  // worker-show で終了を確認したら worker-stop なしで完了へ収束する。
  world.orca.set_status(dispatch, OrcaStatusSample::Known(OrcaWorkerStatus::Completed));
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  let stop_calls_final = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
  assert_eq!(stop_calls_final, stop_calls_before_crash, "still 0 worker-stop resends");
  assert_eq!(world.outbox_status(stop_key.as_str()), ["delivered"]);
}

#[test]
fn graceful_stop_before_worker_stop_rolls_back_send_marker_and_stops_on_restart() {
  use worksteal_domain::{RequestedAction, RestrictedAction};
  use worksteal_runtime::{
    ControlInput, FakeClock, IdempotencyKey, LieutenantNotice, OrcaCall, PortBundle, RetrySchedule, RuntimeInput,
    SyncDriver, TaskControl,
  };

  for lose_start in [false, true] {
    let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
    world.boot();
    let task = world.enqueue(ALPHA, &[144]);
    if lose_start {
      world.orca.lose_next_start_response();
    }
    world.timer(TimerInput::ScheduleRound);
    let epoch = world.lease_epoch(ALPHA, &task).expect("epoch");
    let spawn_key = IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).expect("key");
    let dispatch = world.orca.dispatch_for(&spawn_key).cloned().expect("started in orca");
    let stop_key = format!("interrupt:{ALPHA}:{task}:{}", epoch.get());

    // lose_start=false: 既知 dispatch 停止で worker-stop 呼出し直前に通常停止を受理する。
    // lose_start=true : dispatch 未記録停止で lookup 完了（StopTargetLocated）直後かつ worker-stop 呼出し前に通常停止を受理する。
    let driver = SyncDriver::new(world.config_path(), env());
    let clock = FakeClock::new(TimestampSecs::new(world.now));
    let mut ports = PortBundle {
      github: &mut world.github,
      orca: &mut world.orca,
      git: &mut world.git,
      host: &mut world.host,
      notifier: &mut world.notifier,
    };
    let mut checks = 0_u32;
    let stop_after = if lose_start { 2 } else { 0 };
    let report = driver.drive_until(
      world.core.as_mut().expect("core"),
      &mut ports,
      &clock,
      RuntimeInput::Control(ControlInput::Task(TaskControl::RequestRestricted {
        repo: repo(ALPHA),
        task: task.clone(),
        action: RequestedAction::Restricted(RestrictedAction::ForcePush),
      })),
      &mut || {
        let should_stop = checks >= stop_after;
        checks += 1;
        should_stop
      },
    );
    assert!(report.interrupted, "lose_start={lose_start}: must stop gracefully before worker-stop");
    assert!(report.fatal.is_none(), "{report:?}");
    let stops_before = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
    assert_eq!(stops_before, 0, "lose_start={lose_start}: worker-stop must not have been called yet");

    // 再起動前に SQLite 上で dispatch が保存され、送信マーカーではなく未送信状態へ復元されていることを明示検証する。
    let db = rusqlite::Connection::open(world.db_path()).expect("open db");
    let (status, error_code, stored_dispatch): (String, Option<String>, Option<String>) = db
      .query_row(
        "SELECT status, last_error_code, json_extract(payload_json, '$.dispatch_id') FROM outbox_entries WHERE idempotency_key = ?1",
        [&stop_key],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
      )
      .expect("read stop row");
    drop(db);
    assert_eq!(status, "failed_retry", "lose_start={lose_start}");
    assert_eq!(
      stored_dispatch.as_deref(),
      Some(dispatch.as_str()),
      "lose_start={lose_start}: dispatch must be persisted"
    );
    let expected_code = if lose_start { "LocatedStopPending" } else { "StoppedBeforeStop" };
    assert_eq!(error_code.as_deref(), Some(expected_code), "lose_start={lose_start}: send marker must be rolled back");

    // 再起動しても STOP_UNKNOWN へ誤遷移せず、worker-stop が 1 回実行されて完了する。
    world.boot();
    world.advance(RetrySchedule::MAX_BACKOFF_SECS);
    world.timer(TimerInput::OutboxDue);
    let stops_after = world.orca.calls().iter().filter(|c| matches!(c, OrcaCall::Stop(_))).count();
    assert_eq!(stops_after, 1, "lose_start={lose_start}: worker-stop must execute once after restart");
    assert!(world.orca.is_stopped(&dispatch), "lose_start={lose_start}: worker must be stopped");
    assert_eq!(world.outbox_status(&stop_key), ["delivered"]);
    let stop_unconfirmed =
      world.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::StopUnconfirmed { .. })).count();
    assert_eq!(stop_unconfirmed, 0, "lose_start={lose_start}: must NOT emit StopUnconfirmed on graceful stop");
  }
}

#[test]
fn located_stop_pending_preserves_handover_across_graceful_stop_and_restart() {
  use worksteal_domain::{RequestedAction, RestrictedAction, WorktreeState};
  use worksteal_runtime::{
    ControlInput, FakeClock, IdempotencyKey, LieutenantNotice, PortBundle, RetrySchedule, RuntimeInput, SyncDriver,
    TaskControl, WorktreeInspection,
  };

  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.boot();
  let task = world.enqueue(ALPHA, &[146]);
  world.orca.lose_next_start_response();
  world.timer(TimerInput::ScheduleRound);
  let epoch1 = world.lease_epoch(ALPHA, &task).expect("epoch1");
  let spawn1 = IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch1.get())).expect("spawn1");
  let dispatch1 = world.orca.dispatch_for(&spawn1).cloned().expect("started in orca");
  let stop1 = format!("interrupt:{ALPHA}:{task}:{}", epoch1.get());

  // StopTargetLocated 到達後・worker-stop 呼出し前に通常停止し、LocatedStopPending へ巻き戻す。
  let driver = SyncDriver::new(world.config_path(), env());
  let clock = FakeClock::new(TimestampSecs::new(world.now));
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut world.orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let mut checks = 0_u32;
  let report = driver.drive_until(
    world.core.as_mut().expect("core"),
    &mut ports,
    &clock,
    RuntimeInput::Control(ControlInput::Task(TaskControl::RequestRestricted {
      repo: repo(ALPHA),
      task: task.clone(),
      action: RequestedAction::Restricted(RestrictedAction::ForcePush),
    })),
    &mut || {
      let should_stop = checks >= 2;
      checks += 1;
      should_stop
    },
  );
  assert!(report.interrupted);
  assert!(report.fatal.is_none(), "{report:?}");

  // stop1 が LocatedStopPending のまま未完了の間に、回復→新世代（引き継ぎ）を積む。
  // 旧実装（LOCATED_STOP_FAILED）では interrupt_state が DeadLetter 扱いとなり引き継ぎが破棄・Escalated されていた。
  let db = rusqlite::Connection::open(world.db_path()).expect("open db");
  let worktree_raw: String = db
    .query_row("SELECT worktree_path FROM worker_dispatches WHERE task_key = ?1", [task.as_str()], |r| r.get(0))
    .expect("read worktree");
  let hold_until = i64::try_from(world.now + 7200).expect("i64");
  db.execute(
    "UPDATE outbox_entries SET next_at = ?1 WHERE idempotency_key = ?2",
    rusqlite::params![hold_until, &stop1],
  )
  .expect("defer stop1 until handover is queued");
  drop(db);
  let wt = worksteal_runtime::WorktreePath::parse(std::path::Path::new(&worktree_raw)).expect("wt");
  world.git.set_inspection(
    wt,
    WorktreeInspection {
      state: WorktreeState::NoPrClean,
      unpushed_safe: true,
      inspected_at: TimestampSecs::new(world.now + 3600),
      pushed_branch: None,
    },
  );

  world.boot();
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(ALPHA), task: task.clone() }));
  world.advance(3600);
  world.timer(TimerInput::CooldownSweep);
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  // stop1 が LocatedStopPending のまま OutboxDue を回しても引き継ぎが破棄されず保留維持される。
  world.timer(TimerInput::OutboxDue);
  let epoch2 = world.lease_epoch(ALPHA, &task).expect("handover lease must NOT be aborted by LocatedStopPending");
  assert!(epoch2.get() > epoch1.get());

  // その後 stop1 の期限が来て停止が完了すると、保留していた新世代起動と引き継ぎ通知がそのまま完了する。
  world.advance(7200 + RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);

  assert!(world.orca.is_stopped(&dispatch1), "old worker must be stopped");
  assert_eq!(world.outbox_status(&stop1), ["delivered"]);
  let handovers =
    world.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::Handover { .. })).count();
  assert_eq!(handovers, 1, "handover must not be aborted/superseded by LocatedStopPending");
}

#[test]
fn known_dispatch_open_stop_gets_lookup_run_on_acknowledge_and_blocks_all_repo_launches() {
  use worksteal_domain::{OrcaWorkerStatus, RequestedAction, RestrictedAction};
  use worksteal_runtime::{
    ControlInput, IdempotencyKey, OrcaStatusSample, PortError, PortErrorKind, ReadOnlySnapshot, RetrySchedule,
    SqliteStore, TaskControl,
  };

  let beta = "acme/beta";
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1), RepoSpec::new(beta, 1)], false);
  let mut store = SqliteStore::open(&world.db_path(), 1000).expect("open store");
  assert!(store.bind_orca_run("run_old").expect("bind").admits());
  drop(store);
  world.boot();

  let task_a = world.enqueue(ALPHA, &[145]);
  world.timer(TimerInput::ScheduleRound);
  let epoch_a = world.lease_epoch(ALPHA, &task_a).expect("epoch");
  let spawn_a = IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task_a}:{}", epoch_a.get())).expect("key");
  let dispatch_a = world.orca.dispatch_for(&spawn_a).cloned().expect("dispatch");
  world.orca.set_status(dispatch_a.clone(), OrcaStatusSample::Known(OrcaWorkerStatus::Working));

  // Run 切替前に dispatch 既知の停止が StopUnknown 監視中（lookup_run = None）になる。
  world.orca.fail_next_stop(PortError::new(PortErrorKind::StopUnknown, "stop_unknown"));
  world.control(ControlInput::Task(TaskControl::RequestRestricted {
    repo: repo(ALPHA),
    task: task_a.clone(),
    action: RequestedAction::Restricted(RestrictedAction::ForcePush),
  }));
  let stop_a = format!("interrupt:{ALPHA}:{task_a}:{}", epoch_a.get());
  assert_eq!(world.outbox_status(&stop_a), ["failed_retry"]);

  // Run が切り替わって acknowledge-orca-run を実行すると、既存 dispatch 既知停止にも lookup_run = run_old が記録される。
  world.core = None;
  let mut store = SqliteStore::open(&world.db_path(), 1000).expect("open store");
  let hash = store.load_shell().expect("load").config_hash;
  store
    .acknowledge_orca_run(
      ("run_new", &hash),
      TimestampSecs::new(world.now),
      |_, _, _| Err(worksteal_runtime::StoreError::RecoveryHeld("no open launches".into())),
      &mut |_, _, _| Err(worksteal_runtime::StoreError::RecoveryHeld("no unidentified stops".into())),
    )
    .expect("acknowledge run change");
  drop(store);

  let inspected = ReadOnlySnapshot::inspect(&world.db_path()).expect("inspect");
  assert_eq!(inspected.identified_stops, 1, "known-dispatch open stop must be counted in identified_stops");

  // 再起動後、別リポジトリ beta の新規起動は旧 Run 停止完了まで保留される。
  world.boot();
  let task_b = world.enqueue(beta, &[200]);
  world.timer(TimerInput::ScheduleRound);
  let spawn_b = IdempotencyKey::parse(&format!("spawn:{beta}:{task_b}:2")).expect("spawn_b");
  assert!(world.orca.dispatch_for(&spawn_b).is_none(), "beta launch must be held while old-run stop is open");

  // alpha の旧 Run 停止が worker-show で終了確認されると、beta の新規起動が解禁される。
  world.orca.set_status(dispatch_a, OrcaStatusSample::Known(OrcaWorkerStatus::Completed));
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox_status(&stop_a), ["delivered"]);
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert!(world.orca.dispatch_for(&spawn_b).is_some(), "beta launch must proceed once old-run stop finishes");
}
