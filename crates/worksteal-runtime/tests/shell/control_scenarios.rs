//! 制御入力・Webhook の重複・起動の手順の結合試験。

use worksteal_domain::{
  DomainError, EjectionReason, ObservedGitHubState, OrcaWorkerStatus, PrNumber, TaskState, TimestampSecs, WorktreeState,
};
use worksteal_runtime::{
  ControlInput, ControlReply, FatalError, GatewayError, GitCall, HeartbeatInput, IssueSnapshot, ObservationInput,
  OrcaCall, OrcaStatusSample, PoolControl, RepoSnapshot, ReportControl, RuntimeEnvelope, RuntimeInput, StartupOutcome,
  TimerInput, WebhookDelivery, WebhookEvent, WorktreeActivity, WorktreeInspection, WorktreePath,
};

use crate::support::{RepoSpec, World, repo};

const ALPHA: &str = "acme/alpha";

/// 世代 `0` と旧世代の報告は `StaleEpoch` で拒否し、数える（§5.4）。
#[test]
fn zero_and_stale_epochs_are_rejected_and_counted() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[1]);
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased").get();
  let stale = GatewayError::Rejected(DomainError::StaleEpoch);
  for raw in [0, epoch + 1] {
    let report = ReportControl::VerifyEpoch { repo: repo(ALPHA), task: task.clone(), epoch: raw };
    assert_eq!(world.control(ControlInput::Report(report)).replies, vec![ControlReply::Rejected(stale.clone())]);
  }
  let report = ReportControl::VerifyEpoch { repo: repo(ALPHA), task: task.clone(), epoch };
  assert_eq!(world.control(ControlInput::Report(report)).replies, vec![ControlReply::EpochValid]);
  assert_eq!(world.core().view().counters().stale_epoch_rejections, 2);
}

/// 同じ配送の 2 回目は捨てて数え、観測を二重に適用しない（`webhook_dedup` は再起動をまたぐ）。
#[test]
fn duplicate_webhook_is_dropped_and_counted_across_restarts() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let delivery = WebhookDelivery {
    delivery_id_hash: 0xfeed,
    received_at: TimestampSecs::new(world.now),
    event: WebhookEvent::MergeQueue {
      repo: repo(ALPHA),
      pr: PrNumber::new(5).expect("pr"),
      state: ObservedGitHubState::InMergeQueue,
      at: TimestampSecs::new(world.now),
    },
  };
  let input = RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery));
  world.drive(input.clone());
  let commit_seq = world.core().view().commit_seq();
  world.drive(input.clone());
  assert_eq!(world.core().view().counters().duplicate_webhooks, 1);
  world.boot();
  let after_restart = world.core().view().commit_seq();
  world.drive(input);
  assert_eq!(world.core().view().counters().duplicate_webhooks, 1, "the dedup record survives the restart");
  assert_eq!(world.core().view().commit_seq(), after_restart);
  assert!(after_restart >= commit_seq);
}

/// REV36-011：子作業ツリーの作成 → push 防護 → 起動の順に 1 つの配送として実行する。
#[test]
fn launch_prepares_the_worktree_and_guard_before_starting() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[3]);
  world.timer(TimerInput::ScheduleRound);
  let git: Vec<&str> = world
    .git
    .calls()
    .iter()
    .map(|call| match call {
      | GitCall::PrepareChild(_) => "prepare",
      | GitCall::InstallGuard { .. } => "guard",
      | GitCall::Inspect(_) => "inspect",
    })
    .collect();
  assert_eq!(git, vec!["prepare", "guard"]);
  let started: Vec<_> = world
    .orca
    .calls()
    .iter()
    .filter_map(|call| match call {
      | OrcaCall::Start(launch) => Some(launch.worktree.clone()),
      | _ => None,
    })
    .collect();
  let [worksteal_runtime::WorktreeAssignment::Existing(path)] = started.as_slice() else {
    panic!("Orca receives the prepared worktree: {started:?}")
  };
  assert!(path.as_path().ends_with("child-1"));
  assert!(!world.orca.calls().iter().any(|call| matches!(call, OrcaCall::RecordStart(_))), "not a gated pool");
}

fn merge_queue(world: &mut World, id: u64, pr: u64, state: ObservedGitHubState, at: u64) {
  let delivery = WebhookDelivery {
    delivery_id_hash: id,
    received_at: TimestampSecs::new(world.now),
    event: WebhookEvent::MergeQueue {
      repo: repo(ALPHA),
      pr: PrNumber::new(pr).expect("pr"),
      state,
      at: TimestampSecs::new(at),
    },
  };
  world.drive(RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)));
}

/// 冷却の起点はループの時刻で、Webhook の `at`（GitHub 側の更新時刻）ではない。
#[test]
fn webhook_event_time_does_not_drive_the_clock() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[1]);
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased").get();
  let pr = Some(PrNumber::new(40).expect("pr"));
  world.control(ControlInput::Report(ReportControl::ReportStatus { repo: repo(ALPHA), task: task.clone(), epoch, pr }));
  let long_ago = world.now - 500_000;
  merge_queue(&mut world, 1, 40, ObservedGitHubState::InMergeQueue, long_ago);
  merge_queue(&mut world, 2, 40, ObservedGitHubState::Ejected(EjectionReason::CiFailed), long_ago + 1);
  let cooldown = world.task(ALPHA, &task);
  assert_eq!(cooldown.state, TaskState::Cooldown);
  let retry_at = cooldown.retry.next_retry_at.expect("cooldown deadline").get();
  assert!(retry_at > world.now, "the cooldown starts at the loop time, not at the payload time ({retry_at})");
}

/// ポーリングのスナップショットは未知の Issue からタスクを 1 回だけ作り、除外ラベルの付け外しに従う。
#[test]
fn repository_poll_creates_tasks_once_and_follows_labels() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let issue = |number: u64, excluded_by_label: bool| IssueSnapshot {
    number: crate::support::issue(number),
    closed: false,
    is_bug: false,
    excluded_by_label,
    parent: None,
    blocked_by: Vec::new(),
    updated_at: TimestampSecs::new(10),
  };
  let snapshot = |issues: Vec<IssueSnapshot>, at: u64| RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(at),
    issues,
    pull_requests: Vec::new(),
  };
  let poll = |world: &mut World, issues: Vec<IssueSnapshot>| {
    let at = world.now;
    world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snapshot(issues, at))));
  };
  poll(&mut world, vec![issue(1, false), issue(2, true)]);
  world.advance(60);
  poll(&mut world, vec![issue(1, false), issue(2, true)]);
  let tasks = || world.core().view().scheduler().pools[0].tasks.clone();
  assert_eq!(tasks().len(), 1, "the labelled issue creates no task and a repeated poll creates nothing new");
  assert!(!tasks()[0].excluded_by_label);
  world.advance(60);
  poll(&mut world, vec![issue(1, true)]);
  let tasks = world.core().view().scheduler().pools[0].tasks.clone();
  assert!(tasks[0].excluded_by_label, "a label added later excludes the existing task");
}

/// ドメインの失効で出た中断と、再割当（Q13）の中断は同じキーで、2 つ目は挿入されず写しにも残らない。
#[test]
fn domain_and_handover_interrupts_collapse_into_one_row() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[1]);
  world.timer(TimerInput::ScheduleRound);
  let first = world.lease_epoch(ALPHA, &task).expect("leased");
  let worker = world.task_worker(ALPHA, &task);
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch: first,
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  }));
  let interrupt = format!("interrupt:{ALPHA}:{task}:{}", first.get());
  assert_eq!(world.outbox_status(&interrupt), vec!["delivered"], "the domain interrupt was delivered");
  world.control(ControlInput::Pool(PoolControl::RecoverWorker { repo: repo(ALPHA), worker }));
  world.advance(3_600);
  world.timer(TimerInput::CooldownSweep);
  let child = WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path");
  let inspection = WorktreeInspection {
    state: WorktreeState::NoPrClean,
    unpushed_safe: true,
    inspected_at: TimestampSecs::new(world.now),
    pushed_branch: None,
  };
  world.git.set_inspection(child, inspection);
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert!(world.lease_epoch(ALPHA, &task).is_some_and(|epoch| epoch > first), "reassigned");
  assert_eq!(world.outbox_status(&interrupt), vec!["delivered"], "the Q13 interrupt collapsed into the delivered row");
  assert_eq!(world.outbox_status(&format!("handover:{ALPHA}:{task}:")), vec!["delivered"]);
  let stops = world.orca.calls().iter().filter(|call| matches!(call, OrcaCall::Stop(_))).count();
  assert_eq!(stops, 1, "the previous worker is stopped once");
  assert!(world.core().view().outbox().is_empty(), "no phantom open row is left in memory");
}

/// 停止中に設定が `Busy` を下回る縮小を求めていたら、起動直後の整合で止める（Fail-First）。
#[test]
fn startup_reconciliation_that_cannot_apply_is_fatal() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  world.enqueue(ALPHA, &[1]);
  world.enqueue(ALPHA, &[2]);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.core().view().scheduler().pools[0].busy_count(), 2);
  world.core = None;
  let db = world.db_path();
  world.rewrite_config(&crate::support::config_yaml(&db, &[RepoSpec::new(ALPHA, 1)], false));
  let mut core =
    StartupOutcome::boot(&world.config_path(), &crate::support::env(), crate::support::healthy_budget()).expect("boot");
  let out = core.handle(RuntimeEnvelope { now: TimestampSecs::new(world.now), input: RuntimeInput::Restarted });
  assert!(matches!(out.fatal, Some(FatalError::Inconsistent(_))), "{:?}", out.fatal);
  assert_eq!(core.view().scheduler().pools[0].max_workers.get(), 2, "nothing was applied");
}
