//! Outbox の配送状態機械の結合試験（配送前フェンシング・上限到達・`Unknown` の Orca 状態）。

use worksteal_domain::{OrcaWorkerStatus, RequestedAction, RestrictedAction, TaskState};
use worksteal_runtime::{
  ControlInput, HeartbeatInput, LieutenantNotice, OrcaStatusSample, PortError, PortErrorKind, RetrySchedule,
  RuntimeInput, TaskControl, TimerInput, WorktreeActivity,
};

use crate::support::{RepoSpec, World, repo};

const ALPHA: &str = "acme/alpha";

#[test]
fn handover_after_dead_letter() {
  check_handover_after_retry("dead_letter");
}

#[test]
fn handover_after_superseded_launch() {
  check_handover_after_retry("superseded");
}

#[test]
fn handover_after_successful_launch() {
  check_handover_after_retry("delivered");
}

fn check_handover_after_retry(expected: &str) {
  let (mut world, task, epoch, spawn, notice) = pending_handover();
  if expected == "superseded" {
    let action = RequestedAction::Restricted(RestrictedAction::ForcePush);
    world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(ALPHA), task: task.clone(), action }));
  } else if expected == "dead_letter" {
    world.orca.fail_next_start(PortError::new(PortErrorKind::Rejected, "refused"));
  }
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox_status(&spawn), [expected]);
  world.boot();
  world.timer(TimerInput::OutboxDue);
  let started = expected == "delivered";
  assert_eq!(world.recorded_dispatch(ALPHA, &task, epoch).is_some(), started);
  let notices =
    world.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::Handover { .. })).count();
  assert_eq!(notices, usize::from(started));
  assert_eq!(world.outbox_status(&notice), [if started { "delivered" } else { "superseded" }]);
}

fn pending_handover() -> (World, worksteal_runtime::TaskUlid, worksteal_domain::FencingEpoch, String, String) {
  let (mut world, task, epoch, spawn, notice) = handover_with_stop_failures(0);
  assert_eq!(world.outbox_status(&spawn), ["failed_retry"]);
  world.boot();
  assert_eq!(world.outbox_status(&notice), ["pending"]);
  (world, task, epoch, spawn, notice)
}

fn handover_with_stop_failures(
  stop_failures: usize,
) -> (World, worksteal_runtime::TaskUlid, worksteal_domain::FencingEpoch, String, String) {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  worksteal_runtime::SqliteStore::open(&world.db_path(), 1000).unwrap().bind_orca_run("original").unwrap();
  let task = world.enqueue(ALPHA, &[9]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  for _ in 0..stop_failures {
    world.orca.fail_next_stop(PortError::new(PortErrorKind::Unavailable, "previous worker is still stopping"));
  }
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch: world.lease_epoch(ALPHA, &task).expect("first lease"),
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  }));
  world.control(ControlInput::Pool(worksteal_runtime::PoolControl::RecoverWorker { repo: repo(ALPHA), worker }));
  world.advance(3600);
  world.timer(TimerInput::CooldownSweep);
  let path = worksteal_runtime::WorktreePath::parse(&world.dir.path().join("worktrees/child-1")).expect("path");
  world.git.set_inspection(
    path,
    worksteal_runtime::WorktreeInspection {
      state: worksteal_domain::WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: true,
      inspected_at: worksteal_domain::TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  if stop_failures == 0 {
    world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "busy"));
  }
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("reassigned");
  let spawn = format!("spawn:{ALPHA}:{task}:{}", epoch.get());
  let notice = format!("handover:{ALPHA}:{task}:{}", epoch.get());

  (world, task, epoch, spawn, notice)
}

#[test]
fn handover_waits_for_the_old_interrupt_through_restart() {
  let (mut world, _, _, spawn, notice) = handover_with_stop_failures(2);
  assert_eq!(world.outbox_status(&spawn), ["pending"]);
  world.boot();
  assert_eq!(world.orca.distinct_starts(), 1);
  assert_eq!(world.outbox_status(&notice), ["pending"]);
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.orca.distinct_starts(), 2);
  assert_eq!(world.outbox_status(&spawn), ["delivered"]);
  assert_eq!(world.outbox_status(&notice), ["delivered"]);
}

/// PRRT_kwDOWNkIuc7DZZsD：引き継ぎ時の旧担当停止命令が再試行上限で `dead_letter` になったとき、
/// 新起動を送信せず（安全性維持）、新起動・引き継ぎ通知を `superseded` にしてタスクを回復可能な `Escalated` へ移す。
#[test]
fn handover_interrupt_dead_letter_escalates_task_and_supersedes_launch() {
  let max_attempts = usize::try_from(RetrySchedule::MAX_ATTEMPTS).unwrap();
  let (mut world, task, _, spawn, notice) = handover_with_stop_failures(max_attempts);
  let interrupt = format!("interrupt:{ALPHA}:{task}:1");
  for _ in 0..max_attempts {
    world.advance(RetrySchedule::MAX_BACKOFF_SECS);
    world.timer(TimerInput::OutboxDue);
  }
  assert_eq!(world.outbox_status(&interrupt), ["dead_letter"]);
  assert_eq!(world.orca.distinct_starts(), 1, "new launch must never be sent while old stop is unconfirmed");
  assert_eq!(world.outbox_status(&spawn), ["superseded"], "pending launch must not stall forever");
  assert_eq!(world.outbox_status(&notice), ["superseded"], "handover notice must not stall forever");
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated, "task must enter recoverable Escalated state");
  let view = world.core().view();
  let repo_key = view.interns().repo_key(&repo(ALPHA)).expect("repo key");
  let index = view.scheduler().find_pool_index(repo_key).expect("pool");
  assert_eq!(view.scheduler().pools[index].busy_count(), 0, "worker slot must be released back to Idle");
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(ALPHA), task: task.clone() }));
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued, "operator must be able to recover the escalated task");
}

#[test]
fn handover_rechecks_permission_after_stopping_and_inspecting_before_send() {
  use worksteal_runtime::{GitCall, OrcaCall, PoolControl, PortBundle, RuntimeEnvelope, SyncDriver};
  let (mut world, task, epoch, spawn, notice) = pending_handover();
  let old = world
    .orca
    .calls()
    .iter()
    .find_map(|call| match call {
      | OrcaCall::Stop(id) => Some(id.clone()),
      | _ => None,
    })
    .expect("previous dispatch received its interrupt");
  assert!(world.orca.is_stopped(&old));
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  let now = worksteal_domain::TimestampSecs::new(world.now);
  let due =
    world.core.as_mut().unwrap().handle(RuntimeEnvelope { now, input: RuntimeInput::Timer(TimerInput::OutboxDue) });
  let [launch] = due.requests.try_into().expect("one handover to prepare");
  let before = world.git.calls().len();
  let prepared = SyncDriver::new(world.config_path(), crate::support::env()).execute(
    &mut PortBundle {
      github: &mut world.github,
      orca: &mut world.orca,
      git: &mut world.git,
      host: &mut world.host,
      notifier: &mut world.notifier,
    },
    launch,
  );
  assert!(world.git.calls()[before..].iter().any(|call| matches!(call, GitCall::Inspect(_))));
  world.control(ControlInput::Pool(PoolControl::Pause { repo: repo(ALPHA) }));
  let denied = world.core.as_mut().unwrap().handle(RuntimeEnvelope { now, input: prepared });
  assert!(denied.fatal.is_none() && denied.requests.is_empty());
  world.boot();
  assert_eq!(world.orca.distinct_starts(), 1);
  assert!(world.recorded_dispatch(ALPHA, &task, epoch).is_none());
  assert_eq!(world.outbox_status(&spawn), ["failed_retry"]);
  assert_eq!(world.outbox_status(&notice), ["pending"]);
  world.control(ControlInput::Pool(PoolControl::Resume { repo: repo(ALPHA) }));
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.orca.distinct_starts(), 2);
  assert_eq!(world.outbox_status(&notice), ["delivered"]);
}

#[test]
fn an_absent_handover_after_an_in_flight_crash_recovers_the_previous_tree() {
  check_absent_handover(false);
}

#[test]
fn graceful_stop_before_authorized_send_recovers_the_previous_tree() {
  check_absent_handover(true);
}

fn stop_at_send_marker(world: &mut World, spawn: &str, fail_commit: bool) -> worksteal_runtime::DriveReport {
  use worksteal_runtime::{FakeClock, OrcaCall, PortBundle, SyncDriver};
  let db = world.raw();
  let attempts = || {
    db.query_row("SELECT attempt FROM outbox_entries WHERE idempotency_key=?1", [spawn], |r| r.get::<_, i64>(0))
      .unwrap()
  };
  let before = attempts();
  let sends = |world: &World| world.orca.calls().iter().filter(|call| matches!(call, OrcaCall::Start(_))).count();
  let starts = sends(world);
  let driver = SyncDriver::new(world.config_path(), crate::support::env());
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut world.orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let mut marked = false;
  let mut stop = || {
    marked = db
      .query_row(
        "SELECT status='in_flight' AND last_error_code='OrcaSendMayHaveStarted'
       FROM outbox_entries WHERE idempotency_key=?1",
        [spawn],
        |r| r.get(0),
      )
      .unwrap();
    if marked && fail_commit {
      db.execute_batch(
        "CREATE TRIGGER reject_unsent BEFORE UPDATE ON outbox_entries
        WHEN NEW.last_error_code='StoppedBeforeStart' BEGIN SELECT RAISE(ABORT,'stop commit failed'); END;",
      )
      .unwrap();
    }
    marked
  };
  let report = driver.drive_until(
    world.core.as_mut().unwrap(),
    &mut ports,
    &FakeClock::new(worksteal_domain::TimestampSecs::new(world.now)),
    RuntimeInput::Timer(TimerInput::OutboxDue),
    &mut stop,
  );
  assert!(marked && report.interrupted);
  assert_eq!(sends(world) - starts, 0, "no external start after the marker");
  assert_eq!(attempts(), before);
  let code: String =
    db.query_row("SELECT last_error_code FROM outbox_entries WHERE idempotency_key=?1", [spawn], |r| r.get(0)).unwrap();
  assert_eq!(code, if fail_commit { "OrcaSendMayHaveStarted" } else { "StoppedBeforeStart" });
  assert!(!world.notifier.delivered().iter().any(|m| matches!(m.body, LieutenantNotice::Handover { .. })));
  report
}

#[test]
fn failed_graceful_stop_commit_keeps_authorized_send_uncertain() {
  let (mut world, _, _, spawn, notice) = pending_handover();
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  assert!(stop_at_send_marker(&mut world, &spawn, true).fatal.is_some());
  assert_eq!(world.outbox_status(&spawn), ["in_flight"]);
  world.raw().execute_batch("DROP TRIGGER reject_unsent").unwrap();
  world.boot();
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox_status(&spawn), ["failed_retry"]);
  assert_eq!(world.orca.distinct_starts(), 1);
  assert_eq!(world.outbox_status(&notice), ["pending"]);
}

fn check_absent_handover(graceful: bool) {
  let (mut world, task, epoch, spawn, notice) = pending_handover();
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  if graceful {
    assert!(stop_at_send_marker(&mut world, &spawn, false).fatal.is_none());
  } else {
    let step = world.core.as_mut().unwrap().handle(worksteal_runtime::RuntimeEnvelope {
      now: worksteal_domain::TimestampSecs::new(world.now),
      input: RuntimeInput::Timer(TimerInput::OutboxDue),
    });
    assert_eq!(step.requests.len(), 1);
    assert_eq!(world.outbox_status(&spawn), ["in_flight"]);
  }
  let path = worksteal_runtime::WorktreePath::parse(&world.dir.path().join("worktrees/child-1")).unwrap();
  world.git.set_inspection(
    path.clone(),
    worksteal_runtime::WorktreeInspection {
      state: worksteal_domain::WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: false,
      inspected_at: worksteal_domain::TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  let mut store = worksteal_runtime::SqliteStore::open(&world.db_path(), 1000).unwrap();
  assert_eq!(store.bind_orca_run("different").unwrap(), worksteal_runtime::OrcaRunBinding::Refused);
  world.orca.set_lookup_unavailable(true);
  world.boot();
  for _ in 0..=RetrySchedule::MAX_ATTEMPTS {
    world.advance(RetrySchedule::MAX_BACKOFF_SECS);
    world.timer(TimerInput::OutboxDue);
    assert_eq!(world.outbox_status(&spawn), ["failed_retry"]);
    assert_eq!(world.orca.distinct_starts(), 1);
  }
  world.orca.set_lookup_unavailable(false);
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.boot();
  assert_eq!(world.outbox_status(&spawn), ["superseded"]);
  assert_eq!(world.outbox_status(&notice), ["superseded"]);
  world.boot();
  let owner = world.core().view().dispatches().find(|r| r.task == task).unwrap().clone();
  assert!(owner.epoch < epoch);
  assert_eq!(owner.worktree.as_ref(), Some(&path));
  let history: i64 = world
    .raw()
    .query_row("SELECT count(*) FROM worker_dispatches WHERE task_key=?1", [task.as_str()], |r| r.get(0))
    .unwrap();
  assert_eq!(history, 2);
  world.git.set_inspection(
    path,
    worksteal_runtime::WorktreeInspection {
      state: worksteal_domain::WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: true,
      inspected_at: worksteal_domain::TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: owner.worker,
    epoch: owner.epoch,
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  }));
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(ALPHA), task: task.clone() }));
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert!(world.lease_epoch(ALPHA, &task).is_some_and(|new| new > epoch));
  assert_eq!(world.orca.distinct_starts(), 2);
}

#[test]
fn a_started_handover_after_an_in_flight_crash_keeps_the_new_owner() {
  let (mut world, task, epoch, spawn, notice) = pending_handover();
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  let step = world.core.as_mut().unwrap().handle(worksteal_runtime::RuntimeEnvelope {
    now: worksteal_domain::TimestampSecs::new(world.now),
    input: RuntimeInput::Timer(TimerInput::OutboxDue),
  });
  let [request] = step.requests.try_into().expect("one launch");
  let driver = worksteal_runtime::SyncDriver::new(world.config_path(), crate::support::env());
  let mut ports = worksteal_runtime::PortBundle {
    github: &mut world.github,
    orca: &mut world.orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let prepared = driver.execute(&mut ports, request);
  let authorized = world.core.as_mut().unwrap().handle(worksteal_runtime::RuntimeEnvelope {
    now: worksteal_domain::TimestampSecs::new(world.now),
    input: prepared,
  });
  let [start] = authorized.requests.try_into().expect("one authorized launch");
  let _lost = driver.execute(&mut ports, start);
  assert_eq!(world.outbox_status(&spawn), ["in_flight"]);
  assert_eq!(world.orca.distinct_starts(), 2);
  world.git.fail_next_inspect(PortError::new(PortErrorKind::Unavailable, "Git operation in progress"));
  world.boot();
  assert_eq!(world.outbox_status(&spawn), ["delivered"]);
  assert_eq!(world.outbox_status(&notice), ["delivered"]);
  world.boot();
  assert!(world.recorded_dispatch(ALPHA, &task, epoch).is_some());
  assert_eq!(world.orca.distinct_starts(), 2);
}

#[test]
fn sc_014_handover_sent_before_crash_is_redelivered_with_the_same_key() {
  use worksteal_runtime::{PortBundle, RuntimeEnvelope, SyncDriver};
  let (mut world, _, _, spawn, notice) = pending_handover();
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  let now = worksteal_domain::TimestampSecs::new(world.now);
  let driver = SyncDriver::new(world.config_path(), crate::support::env());
  let step =
    world.core.as_mut().unwrap().handle(RuntimeEnvelope { now, input: RuntimeInput::Timer(TimerInput::OutboxDue) });
  let [launch] = step.requests.try_into().expect("one launch");
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut world.orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let input = driver.execute(&mut ports, launch);
  let next = world.core.as_mut().unwrap().handle(RuntimeEnvelope { now, input });
  let [authorized] = next.requests.try_into().expect("one authorized launch");
  let launched = driver.execute(&mut ports, authorized);
  let next = world.core.as_mut().unwrap().handle(RuntimeEnvelope { now, input: launched });
  let [send] = next.requests.try_into().expect("one handover");
  let _uncommitted = driver.execute(&mut ports, send);
  assert_eq!(world.outbox_status(&spawn), ["delivered"]);
  assert_eq!(world.outbox_status(&notice), ["in_flight"]);
  world.boot();
  world.boot();
  let keys: Vec<_> = world
    .notifier
    .delivered()
    .iter()
    .filter(|m| matches!(m.body, LieutenantNotice::Handover { .. }))
    .map(|m| m.idempotency_key.as_str())
    .collect();
  assert_eq!(keys, [notice.as_str(), notice.as_str()]);
  assert_eq!(world.outbox_status(&notice), ["delivered"]);
}

/// 確定と配送の間に禁止操作で `Escalated` になったタスクの起動命令は `Superseded` になり、届かない。
#[test]
fn superseded_launch_never_delivered() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[9]);
  world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "orca is busy"));
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
  let spawn = format!("spawn:{ALPHA}:{task}:{}", epoch.get());
  assert_eq!(world.outbox_status(&spawn), vec!["failed_retry"]);

  let action = RequestedAction::Restricted(RestrictedAction::ForcePush);
  world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(ALPHA), task: task.clone(), action }));
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox_status(&spawn), vec!["superseded"]);
  assert_eq!(world.orca.distinct_starts(), 0, "the stale launch never started a worker");
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.orca.distinct_starts(), 0);
}

#[test]
fn outbox_dead_letter_after_retry_limit() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[11]);
  for _ in 0..RetrySchedule::MAX_ATTEMPTS {
    world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "orca is down"));
  }
  world.notifier.fail_next(PortError::new(PortErrorKind::Rejected, "bot unknown"));
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
  let spawn = format!("spawn:{ALPHA}:{task}:{}", epoch.get());
  for _ in 1..RetrySchedule::MAX_ATTEMPTS {
    world.advance(RetrySchedule::MAX_BACKOFF_SECS);
    world.timer(TimerInput::OutboxDue);
  }
  let rows = world.outbox();
  let launch = rows.iter().find(|(key, ..)| *key == spawn).expect("launch row");
  assert_eq!((launch.2.as_str(), launch.3), ("dead_letter", i64::from(RetrySchedule::MAX_ATTEMPTS)));
  let notices: Vec<_> = rows.iter().filter(|(key, ..)| key.starts_with("dead-letter:")).collect();
  assert_eq!(notices.len(), 1, "one dead-letter notice for the abandoned launch: {rows:?}");
  assert_eq!(notices[0].2, "dead_letter", "the notice itself was rejected and abandoned");
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox().len(), rows.len(), "an abandoned notice does not chain another notice");
  assert_eq!(world.core().view().counters().outbox_dead_letters, 2);
  assert!(world.notifier.delivered().iter().all(|m| !matches!(m.body, LieutenantNotice::DeliveryAbandoned { .. })));
  assert_eq!(world.notifier.attempts(), 1);
}

/// `Unknown` の Orca 状態ではリースを延長も失効もさせない（`evaluate_heartbeat` を呼ばない）。
#[test]
fn unknown_orca_status_does_not_extend_or_fail() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[13]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  let lease = world.task(ALPHA, &task).active_lease.expect("leased");
  world.advance(5_000);
  let sample = |status| {
    RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo: repo(ALPHA),
      worker: worker.clone(),
      epoch: lease.epoch,
      status,
      activity: WorktreeActivity { has_worktree_process: true, has_heavy_queue_job: false },
    })
  };
  world.drive(sample(OrcaStatusSample::Unknown));
  assert_eq!(
    world.task(ALPHA, &task).active_lease,
    Some(lease),
    "Unknown neither extends nor expires the lease even with activity"
  );
  assert_eq!(world.core().view().counters().unknown_status_samples, 1);
  world.drive(sample(OrcaStatusSample::Known(OrcaWorkerStatus::Working)));
  let extended = world.task(ALPHA, &task).active_lease.expect("still leased");
  assert!(extended.effective_activity_at > lease.effective_activity_at, "a known Working sample extends the lease");
}

/// REV37-008：`start_worker` の後に `record_start` だけが失敗しても dispatch と作業ツリーを記録し、後の中断が届く。
#[test]
fn record_start_failure_keeps_the_started_dispatch() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  let task = world.enqueue(ALPHA, &[21]);
  world.orca.fail_next_record(PortError::new(PortErrorKind::Unavailable, "gate state is locked"));
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
  let spawn = worksteal_runtime::IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).expect("key");
  let dispatch = world.orca.dispatch_for(&spawn).cloned().expect("the worker was started");
  assert_eq!(
    world.recorded_dispatch(ALPHA, &task, epoch).as_deref(),
    Some(dispatch.as_str()),
    "the started dispatch is recorded even though record_start failed"
  );
  assert_ne!(world.outbox_status(spawn.as_str()), vec!["dead_letter".to_string()]);

  let action = RequestedAction::Restricted(RestrictedAction::ForcePush);
  world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(ALPHA), task: task.clone(), action }));
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert!(world.orca.is_stopped(&dispatch), "the interrupt reaches the worker whose start was not recorded");
  assert_eq!(world.orca.distinct_starts(), 1);
}

/// REV37-008：`record_start` だけの失敗は再試行で記録し直す。起動は冪等キーで 1 本に重なり、作業ツリーも変わらない。
#[test]
fn record_start_failure_is_retried_on_the_same_worker() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  let task = world.enqueue(ALPHA, &[22]);
  world.orca.fail_next_record(PortError::new(PortErrorKind::Unavailable, "gate state is locked"));
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
  let spawn = format!("spawn:{ALPHA}:{task}:{}", epoch.get());
  assert_eq!(world.outbox_status(&spawn), vec!["failed_retry"]);
  assert_eq!(world.audit_count("GateRecordStartFailed"), 1);
  let worktree = |world: &World| -> Option<String> {
    world
      .raw()
      .query_row(
        "SELECT worktree_path FROM worker_dispatches WHERE task_key = ?1 AND epoch = ?2",
        rusqlite::params![task.as_str(), i64::try_from(epoch.get()).expect("epoch")],
        |row| row.get(0),
      )
      .expect("dispatch row")
  };
  let first = worktree(&world).expect("the worktree is recorded with the dispatch");
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.outbox_status(&spawn), vec!["delivered"]);
  let records = world.orca.calls().iter().filter(|c| matches!(c, worksteal_runtime::OrcaCall::RecordStart(_))).count();
  assert_eq!(records, 2, "record_start is retried");
  assert_eq!(world.orca.distinct_starts(), 1, "the retry reuses the started worker");
  assert_eq!(worktree(&world), Some(first), "the worktree of the running worker does not change");
}

#[test]
fn sc_014_unidentified_interrupt_survives_restart_until_orca_can_resolve_it() {
  for started in [true, false] {
    let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
    let task = world.enqueue(ALPHA, &[70]);
    if started {
      world.orca.lose_next_start_response();
    } else {
      world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "start unavailable"));
    }
    world.timer(TimerInput::ScheduleRound);
    let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
    let spawn = worksteal_runtime::IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{}", epoch.get())).unwrap();
    let interrupt = format!("interrupt:{ALPHA}:{task}:{}", epoch.get());
    assert!(world.recorded_dispatch(ALPHA, &task, epoch).is_none());
    let dispatch = world.orca.dispatch_for(&spawn).cloned();
    assert_eq!(dispatch.is_some(), started);

    world.orca.set_lookup_unavailable(true);
    let action = RequestedAction::Restricted(RestrictedAction::ForcePush);
    world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(ALPHA), task, action }));
    for _ in 0..=RetrySchedule::MAX_ATTEMPTS {
      world.advance(RetrySchedule::MAX_BACKOFF_SECS);
      world.timer(TimerInput::OutboxDue);
      assert_eq!(world.outbox_status(&interrupt), vec!["failed_retry"]);
    }
    world.boot();
    let notices = |world: &World| {
      world.notifier.delivered().iter().filter(|m| matches!(&m.body, LieutenantNotice::StopUnconfirmed { .. })).count()
    };
    assert_eq!(notices(&world), 0);
    let changed = crate::support::config_yaml(&world.db_path(), &[RepoSpec::new(ALPHA, 1)], false)
      .replace("lieutenant_bot: lieutenant", "lieutenant_bot: Replacement\n    escalation:\n      channel: stdout");
    world.rewrite_config(&changed);
    world.boot();
    world.orca.set_lookup_unavailable(false);
    if started {
      for _ in 0..2 {
        world.orca.fail_next_stop(PortError::new(PortErrorKind::Rejected, "stop refused"));
        world.advance(RetrySchedule::MAX_BACKOFF_SECS);
        world.timer(TimerInput::OutboxDue);
        assert_eq!(world.outbox_status(&interrupt), ["failed_retry"]);
        assert_eq!(notices(&world), 1);
        world.boot();
        world.orca.set_lookup_unavailable(true);
      }
    }
    world.advance(RetrySchedule::MAX_BACKOFF_SECS);
    world.timer(TimerInput::OutboxDue);
    assert_eq!(world.outbox_status(&interrupt), vec!["delivered"]);
    world.boot();
    world.timer(TimerInput::OutboxDue);
    if let Some(dispatch) = dispatch {
      assert!(world.orca.is_stopped(&dispatch));
      let message = world
        .notifier
        .delivered()
        .iter()
        .find(|m| matches!(&m.body, LieutenantNotice::StopUnconfirmed {dispatch: found, ..} if found == &dispatch))
        .unwrap();
      assert_eq!(message.repo, repo(ALPHA));
      assert_eq!(message.target_bot, "lieutenant");
      assert_eq!(message.channel, Some(worksteal_runtime::EscalationChannel::OrcaMail));
    }
    let stops = world.orca.calls().iter().filter(|call| matches!(call, worksteal_runtime::OrcaCall::Stop(_))).count();
    assert_eq!(stops, if started { 3 } else { 0 });
    assert_eq!(notices(&world), usize::from(started));
  }
}

#[test]
fn issue43_pending_launch_rechecks_the_allowed_model() {
  let repos = [RepoSpec::new(ALPHA, 1)];
  let mut world = World::start(&repos, false);
  world.enqueue(ALPHA, &[43]);
  world.git.fail_next_prepare(PortError::new(PortErrorKind::Unavailable, "prepare unavailable"));
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.outbox_status("spawn:"), ["failed_retry"]);
  let starts = |world: &World| {
    world.orca.calls().iter().filter(|call| matches!(call, worksteal_runtime::OrcaCall::Start(_))).count()
  };
  assert_eq!(starts(&world), 0);
  let yaml = crate::support::config_yaml(&world.db_path(), &repos, false);
  world.rewrite_config(&yaml.replace("gemini-4-neon-medium", "gemini-4-neon-low"));
  let report = world.drive(RuntimeInput::Config(worksteal_runtime::ConfigInput::ReloadRequested));
  assert!(matches!(report.replies.as_slice(), [worksteal_runtime::ControlReply::Reloaded(..)]));
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(starts(&world), 0, "the queued model lost its permission");
}

#[test]
fn issue43_pending_launch_rechecks_the_gate() {
  use worksteal_runtime::{GateDenial, OrcaCall, StartGateVerdict};

  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  world.enqueue(ALPHA, &[43]);
  world.git.fail_next_prepare(PortError::new(PortErrorKind::Unavailable, "prepare unavailable"));
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.outbox_status("spawn:"), ["failed_retry"]);
  assert!(!world.orca.calls().iter().any(|call| matches!(call, OrcaCall::Start(_))));
  world.orca.set_gate(repo(ALPHA), StartGateVerdict::Denied(GateDenial::MinGap));
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.orca.calls().iter().filter(|call| matches!(call, OrcaCall::Start(_))).count(), 0);
}

#[test]
fn sc_044_issue43_pause_before_retry_blocks_send() {
  assert_eq!(starts_after_worktree_preparation(true), 0);
}

#[test]
fn issue43_current_permission_allows_one_retry() {
  assert_eq!(starts_after_worktree_preparation(false), 1);
}

fn starts_after_worktree_preparation(pause: bool) -> usize {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[43]);
  world.git.fail_next_guard(PortError::new(PortErrorKind::Unavailable, "guard unavailable"));
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.outbox_status("spawn:"), ["failed_retry"]);
  assert_eq!(world.git.prepared_count(), 1);
  if pause {
    world.control(ControlInput::Pool(worksteal_runtime::PoolControl::Pause { repo: repo(ALPHA) }));
  }
  world.advance(RetrySchedule::MAX_BACKOFF_SECS);
  world.timer(TimerInput::OutboxDue);
  world.orca.calls().iter().filter(|call| matches!(call, worksteal_runtime::OrcaCall::Start(_))).count()
}
