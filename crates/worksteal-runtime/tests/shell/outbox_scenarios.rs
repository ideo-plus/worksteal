//! Outbox の配送状態機械の結合試験（配送前フェンシング・上限到達・`Unknown` の Orca 状態）。

use worksteal_domain::{OrcaWorkerStatus, RequestedAction, RestrictedAction, TaskState};
use worksteal_runtime::{
  ControlInput, HeartbeatInput, LieutenantNotice, OrcaStatusSample, PortError, PortErrorKind, RetrySchedule,
  RuntimeInput, TaskControl, TimerInput, WorktreeActivity,
};

use crate::support::{RepoSpec, World, repo};

const ALPHA: &str = "acme/alpha";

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
