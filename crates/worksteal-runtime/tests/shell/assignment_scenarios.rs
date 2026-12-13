//! 割当・引き継ぎ・外部判定の結合試験（SC-014・SC-043・Q5・D3・Q13・Q16）。

use worksteal_domain::{
  EjectionReason, EscalationReason, ObservedGitHubState, OrcaWorkerStatus, PrNumber, TaskState, TimestampSecs,
  WorktreeState,
};
use worksteal_runtime::{
  ControlInput, ControlReply, GateDenial, GateInput, GitCall, HeartbeatInput, IssueSnapshot, LieutenantNotice,
  ObservationInput, OrcaCall, OrcaStatusSample, PoolControl, PortError, PortErrorKind, PullRequestSnapshot,
  RepoSnapshot, ReportControl, RuntimeInput, StartGateVerdict, TaskControl, TimerInput, WebhookDelivery, WebhookEvent,
  WorktreeActivity, WorktreeInspection, WorktreePath,
};

use crate::support::{RepoSpec, World, issue, repo};

const ALPHA: &str = "acme/alpha";

fn pr(n: u64) -> PrNumber {
  PrNumber::new(n).expect("pr")
}

fn webhook(world: &mut World, id: u64, pr_number: u64, state: ObservedGitHubState) {
  let delivery = WebhookDelivery {
    delivery_id_hash: id,
    received_at: TimestampSecs::new(world.now),
    event: WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(pr_number), state, at: TimestampSecs::new(world.now) },
  };
  world.drive(RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)));
}

fn link_pr(world: &mut World, task: &worksteal_runtime::TaskUlid, pr_number: u64) {
  let epoch = world.lease_epoch(ALPHA, task).expect("leased").get();
  let report = ReportControl::ReportStatus { repo: repo(ALPHA), task: task.clone(), epoch, pr: Some(pr(pr_number)) };
  world.control(ControlInput::Report(report));
  assert_eq!(world.task(ALPHA, task).pr_number, Some(pr(pr_number)));
}

fn started_keys(world: &World) -> Vec<String> {
  world
    .orca
    .calls()
    .iter()
    .filter_map(|call| match call {
      | OrcaCall::Start(launch) => Some(launch.idempotency_key.as_str().to_string()),
      | _ => None,
    })
    .collect()
}

#[test]
fn sc_043_manual_completion_after_close_leak() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[261, 262]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 360);
  webhook(&mut world, 1, 360, ObservedGitHubState::InMergeQueue);
  assert_eq!(world.state(ALPHA, &task), TaskState::InMergeQueue);
  let snapshot = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(world.now),
    issues: [(261, true), (262, false)]
      .into_iter()
      .map(|(n, closed)| IssueSnapshot {
        number: issue(n),
        closed,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: Vec::new(),
        updated_at: TimestampSecs::new(world.now),
      })
      .collect(),
    pull_requests: vec![PullRequestSnapshot {
      number: pr(360),
      head_ref_name: None,
      closing_issues: vec![issue(261), issue(262)],
      state: ObservedGitHubState::Merged,
      updated_at: TimestampSecs::new(world.now),
    }],
  };
  world.github.put_repo(snapshot);
  webhook(&mut world, 2, 360, ObservedGitHubState::Merged);
  assert_eq!(world.state(ALPHA, &task), TaskState::AwaitingIssueClose);
  assert!(world.notifier.delivered().is_empty(), "no warning inside the grace period");

  world.advance(121);
  world.timer(TimerInput::IssueCloseSweep);
  world.advance(10);
  world.timer(TimerInput::IssueCloseSweep);
  assert_eq!(world.state(ALPHA, &task), TaskState::AwaitingIssueClose);
  let warnings: Vec<_> = world
    .notifier
    .delivered()
    .iter()
    .filter_map(|m| match &m.body {
      | LieutenantNotice::Escalated { reason: EscalationReason::UnclosedIssuesAfterMerge, unclosed_issues, .. } => {
        Some(unclosed_issues.clone())
      },
      | _ => None,
    })
    .collect();
  assert_eq!(warnings, vec![vec![issue(262)]], "exactly one close-leak warning naming #262");

  world.control(ControlInput::Task(TaskControl::CompleteTask { repo: repo(ALPHA), task: task.clone() }));
  assert_eq!(world.state(ALPHA, &task), TaskState::Completed, "Q16: manual completion after the leak warning");
}

/// MQ 投入で外れたリースの後の再割当（D2 の実差）でも、旧担当へ旧世代の中断と担当 Orca Bot へ引き継ぎ通知が出る。
#[test]
fn sc_014_handover_interrupts_previous_worker() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[70]);
  world.timer(TimerInput::ScheduleRound);
  let first_epoch = world.lease_epoch(ALPHA, &task).expect("first lease");
  let first_dispatch = world.orca.dispatch_for(&key(&format!("spawn:{ALPHA}:{task}:{}", first_epoch.get()))).cloned();
  let first_dispatch = first_dispatch.expect("the first worker was started");
  link_pr(&mut world, &task, 80);
  webhook(&mut world, 1, 80, ObservedGitHubState::InMergeQueue);
  webhook(&mut world, 2, 80, ObservedGitHubState::Ejected(EjectionReason::CiFailed));
  assert_eq!(world.state(ALPHA, &task), TaskState::Cooldown);
  world.advance(3_600);
  world.timer(TimerInput::CooldownSweep);
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued);

  let prior_worktree = WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path");
  world.git.set_inspection(
    prior_worktree,
    WorktreeInspection {
      state: WorktreeState::HasExistingPr { pr_number: pr(80) },
      unpushed_safe: false,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let second_epoch = world.lease_epoch(ALPHA, &task).expect("reassigned");
  assert!(second_epoch > first_epoch);
  assert!(world.orca.is_stopped(&first_dispatch), "the previous worker was stopped");
  let handovers: Vec<_> = world
    .notifier
    .delivered()
    .iter()
    .filter_map(|m| match &m.body {
      | LieutenantNotice::Handover { stale_epoch, new_epoch, .. } => Some((*stale_epoch, *new_epoch)),
      | _ => None,
    })
    .collect();
  assert_eq!(handovers, vec![(first_epoch, second_epoch)]);
  let interrupt = format!("interrupt:{ALPHA}:{task}:{}", first_epoch.get());
  assert_eq!(world.outbox_status(&interrupt), vec!["delivered"]);
  let target: String = world
    .raw()
    .query_row(
      "SELECT json_extract(payload_json, '$.target_bot') FROM outbox_entries WHERE idempotency_key=?1",
      [interrupt],
      |row| row.get(0),
    )
    .expect("handover interrupt retains its notification target");
  assert_eq!(target, "lieutenant");
}

#[test]
fn claude_gate_denied_issues_no_epoch() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 2)], true);
  world.enqueue(ALPHA, &[1]);
  world.enqueue(ALPHA, &[2]);
  world.orca.set_gate(repo(ALPHA), StartGateVerdict::Denied(GateDenial::MinGap));
  let before = world.next_epoch();
  world.timer(TimerInput::ScheduleRound);
  assert!(world.orca.calls().iter().any(|c| matches!(c, OrcaCall::Gate(_))), "the gate was asked first");
  assert_eq!(world.next_epoch(), before, "a denied gate issues no epoch");
  assert!(started_keys(&world).is_empty());

  world.orca.set_gate(repo(ALPHA), StartGateVerdict::Allowed);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.next_epoch(), before + 1, "an allowed gate assigns exactly one task");
  assert_eq!(started_keys(&world).len(), 1);
  let order: Vec<&str> = world
    .orca
    .calls()
    .iter()
    .filter_map(|c| match c {
      | OrcaCall::Start(_) => Some("start"),
      | OrcaCall::RecordStart(_) => Some("record"),
      | _ => None,
    })
    .collect();
  assert_eq!(order, vec!["start", "record"], "record-start follows the start");
}

#[test]
fn worktree_inspection_precedes_reassignment() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch,
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  }));
  assert_eq!(world.lease_epoch(ALPHA, &task), None);
  world.control(ControlInput::Pool(PoolControl::RecoverWorker { repo: repo(ALPHA), worker }));
  world.advance(3_600);
  world.timer(TimerInput::CooldownSweep);
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued);

  let prior_worktree = WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path");
  world.git.set_inspection(
    prior_worktree.clone(),
    WorktreeInspection {
      state: WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: false,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  let before = world.next_epoch();
  world.drive(RuntimeInput::Gate(GateInput::WorktreeInspected {
    repo: repo(ALPHA),
    task: task.clone(),
    worktree: prior_worktree,
    seq: 0,
    result: Err(PortError::new(PortErrorKind::Unavailable, "unrequested")),
  }));
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued, "an unrequested inspection result is ignored");
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.next_epoch(), before, "no epoch is issued before the inspection result arrives");
  assert!(world.git.calls().iter().any(|c| matches!(c, GitCall::Inspect(_))), "the prior worktree was inspected");
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.next_epoch(), before, "an unsafe unpushed diff is escalated instead of reassigned");
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  assert!(
    world
      .notifier
      .delivered()
      .iter()
      .any(|m| matches!(m.body, LieutenantNotice::Escalated { reason: EscalationReason::UnpushedDiffUnsafe, .. }))
  );
}

fn key(text: &str) -> worksteal_runtime::IdempotencyKey {
  worksteal_runtime::IdempotencyKey::parse(text).expect("key")
}

fn gate_and_start_calls(world: &World, from: usize) -> (usize, usize) {
  let round = &world.orca.calls()[from..];
  let gates = round.iter().filter(|c| matches!(c, OrcaCall::Gate(_))).count();
  let starts = round.iter().filter(|c| matches!(c, OrcaCall::Start(_))).count();
  (gates, starts)
}

/// REV37-001：ゲート対象の起動命令が未完了（再試行待ち）の間はゲートを問い直さない（120 秒間隔を破らない）。
#[test]
fn unfinished_launch_only_rechecks_its_own_gate() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 2)], true);
  world.enqueue(ALPHA, &[1]);
  world.enqueue(ALPHA, &[2]);
  world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "orca is busy"));
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(gate_and_start_calls(&world, 0), (2, 1));
  world.advance(30);
  let from = world.orca.calls().len();
  world.timer(TimerInput::ScheduleRound);
  let (gates, starts) = gate_and_start_calls(&world, from);
  assert_eq!(gates, 1, "one final gate check for the retry of the first launch");
  assert!(starts <= 1, "at most one Claude start in the second round, got {starts}");
}

/// REV37-001：ゲートの間隔は全体なので、ゲート対象のプールが複数あっても 1 巡で問い合わせるのは 1 本だけ。
#[test]
fn gate_inquiries_are_serialized_across_gated_pools() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::claude("acme/beta", 1)], true);
  world.enqueue(ALPHA, &[1]);
  world.enqueue("acme/beta", &[2]);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(gate_and_start_calls(&world, 0), (2, 1), "one gated start per round across pools");
  let from = world.orca.calls().len();
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(gate_and_start_calls(&world, from), (2, 1), "the next pool is asked once the first launch is recorded");
}

/// REV37-006：旧担当の終了は、その世代の標本でだけ判定する。同じワーカーが別の世代で `Completed` を報告しても、
/// 旧世代の終了とはみなさない（`unpushed_safe` が真でも既存の作業ツリーを引き継がない）。
#[test]
fn prior_exit_requires_a_sample_of_the_prior_epoch() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let first = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &first);
  let first_epoch = world.lease_epoch(ALPHA, &first).expect("first lease");
  let action = worksteal_domain::RequestedAction::Restricted(worksteal_domain::RestrictedAction::ForcePush);
  world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(ALPHA), task: first.clone(), action }));
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(ALPHA), task: first.clone() }));
  let second = world.enqueue(ALPHA, &[6]);
  world.control(ControlInput::Task(TaskControl::Exclude { repo: repo(ALPHA), task: first.clone() }));
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.task_worker(ALPHA, &second), worker, "the same worker now holds another epoch");
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch: world.lease_epoch(ALPHA, &second).expect("second lease"),
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Completed),
    activity: WorktreeActivity::default(),
  }));
  if let Some(epoch) = world.lease_epoch(ALPHA, &second).map(|e| e.get()) {
    let report =
      ReportControl::ReportComplete { repo: repo(ALPHA), task: second.clone(), epoch, closed_issues: vec![] };
    world.control(ControlInput::Report(report));
  }
  world.control(ControlInput::Task(TaskControl::Unexclude { repo: repo(ALPHA), task: first.clone() }));
  assert_eq!(world.state(ALPHA, &first), TaskState::Queued);

  let prior_worktree = WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path");
  world.git.set_inspection(
    prior_worktree,
    WorktreeInspection {
      state: WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: true,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert!(
    world.lease_epoch(ALPHA, &first).is_none_or(|epoch| epoch == first_epoch),
    "a Completed sample of another epoch does not prove the prior worker exited"
  );
  assert_eq!(world.state(ALPHA, &first), TaskState::Escalated);
}

/// REV37-007・RR37-001：作業ツリー検査の結果は `2 * tick_interval_sec` を過ぎたら使わずに検査し直す。
#[test]
fn stale_worktree_inspection_is_redone() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  let action = worksteal_domain::RequestedAction::Restricted(worksteal_domain::RestrictedAction::ForcePush);
  world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(ALPHA), task: task.clone(), action }));
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(ALPHA), task: task.clone() }));
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued);
  let prior_worktree = WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path");
  world.git.set_inspection(
    prior_worktree.clone(),
    WorktreeInspection {
      state: WorktreeState::HasExistingPr { pr_number: pr(80) },
      unpushed_safe: false,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  let inspections = |world: &World| world.git.calls().iter().filter(|c| matches!(c, GitCall::Inspect(_))).count();
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(inspections(&world), 1);
  world.advance(21);
  world.git.set_inspection(
    prior_worktree,
    WorktreeInspection {
      state: WorktreeState::HasExistingPr { pr_number: pr(80) },
      unpushed_safe: false,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  let before = world.next_epoch();
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(inspections(&world), 2, "a result older than two rounds is discarded and inspected again");
  assert_eq!(world.next_epoch(), before, "no epoch is issued on a stale inspection");
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.next_epoch(), before + 1, "the fresh inspection result is consumed");
}

/// REV37-010：`ScheduleWorker` の準備が拒否されたら `Rejected` を返す（「何も起きなかった」と区別する）。
#[test]
fn schedule_worker_rejection_is_replied() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[1]);
  let worker = worksteal_runtime::WorkerId::parse("no-such-worker").expect("worker id");
  let report = world.control(ControlInput::Pool(PoolControl::ScheduleWorker { repo: repo(ALPHA), worker }));
  assert!(matches!(report.replies.as_slice(), [ControlReply::Rejected(_)]), "{:?}", report.replies);
}

fn handle(world: &mut World, input: RuntimeInput) -> worksteal_runtime::RuntimeOutputs {
  let now = TimestampSecs::new(world.now);
  world.core.as_mut().expect("core").handle(worksteal_runtime::RuntimeEnvelope { now, input })
}

fn gate_seq(out: &worksteal_runtime::RuntimeOutputs) -> Option<u64> {
  out.requests.iter().find_map(|request| match request {
    | worksteal_runtime::PortRequest::CheckStartGate { seq, .. } => Some(*seq),
    | _ => None,
  })
}

/// REV37-007：捨てた古い問い合わせへの判定が遅れて届いても、今の問い合わせの結果として消費しない。
#[test]
fn late_verdict_of_a_dropped_gate_inquiry_is_discarded() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  world.enqueue(ALPHA, &[1]);
  let first = gate_seq(&handle(&mut world, RuntimeInput::Timer(TimerInput::ScheduleRound))).expect("first inquiry");
  world.advance(11);
  let second = gate_seq(&handle(&mut world, RuntimeInput::Timer(TimerInput::ScheduleRound)))
    .expect("the stale inquiry is dropped at the head of the round and asked again");
  assert_ne!(first, second);
  let before = world.next_epoch();
  let verdict = |seq| {
    RuntimeInput::Gate(GateInput::StartGateChecked { repo: repo(ALPHA), seq, verdict: StartGateVerdict::Allowed })
  };
  handle(&mut world, verdict(first));
  assert_eq!(world.next_epoch(), before, "the late verdict of the dropped inquiry is discarded");
  handle(&mut world, verdict(second));
  assert_eq!(world.next_epoch(), before + 1, "the current inquiry is still answered");
}

/// REV37-006：旧担当の世代で `Errored` を見た後に、同じ dispatch の状態が `Unknown` になったら終了とはみなさない
/// （リースを失った後の標本も、そのワーカーの最後の世代の標本として扱う）。
#[test]
fn unknown_sample_after_the_prior_exit_blocks_the_handover() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased");
  let sample = |status| {
    RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo: repo(ALPHA),
      worker: worker.clone(),
      epoch,
      status,
      activity: WorktreeActivity::default(),
    })
  };
  world.drive(sample(OrcaStatusSample::Known(OrcaWorkerStatus::Errored)));
  assert_eq!(world.lease_epoch(ALPHA, &task), None);
  world.drive(sample(OrcaStatusSample::Unknown));
  world.control(ControlInput::Pool(PoolControl::RecoverWorker { repo: repo(ALPHA), worker: worker.clone() }));
  world.advance(3_600);
  world.timer(TimerInput::CooldownSweep);
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued);
  let prior_worktree = WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path");
  world.git.set_inspection(
    prior_worktree,
    WorktreeInspection {
      state: WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: true,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated, "an Unknown prior worker is not handed over");
}

/// REV46-015：標本は `(repo, worker, epoch)` ごとに覚える。旧担当の世代で `Errored` を見た後、同じスロットの
/// ワーカーが別のタスクの新しい世代で `Working` と報告しても、旧担当の終了の標本は上書きされず、引き継げる。
#[test]
fn a_later_sample_of_the_same_worker_slot_keeps_the_prior_exit() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let first = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &first);
  let first_epoch = world.lease_epoch(ALPHA, &first).expect("first lease");
  let sample = |epoch, status| {
    RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo: repo(ALPHA),
      worker: worker.clone(),
      epoch,
      status: OrcaStatusSample::Known(status),
      activity: WorktreeActivity::default(),
    })
  };
  world.drive(sample(first_epoch, OrcaWorkerStatus::Errored));
  assert_eq!(world.lease_epoch(ALPHA, &first), None, "the prior lease failed");
  world.control(ControlInput::Pool(PoolControl::RecoverWorker { repo: repo(ALPHA), worker: worker.clone() }));
  world.advance(3_600);
  world.timer(TimerInput::CooldownSweep);
  world.control(ControlInput::Task(TaskControl::Exclude { repo: repo(ALPHA), task: first.clone() }));
  let second = world.enqueue(ALPHA, &[6]);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.task_worker(ALPHA, &second), worker, "the same worker slot now holds another epoch");
  let second_epoch = world.lease_epoch(ALPHA, &second).expect("second lease");
  world.drive(sample(second_epoch, OrcaWorkerStatus::Working));
  let report = ReportControl::ReportComplete {
    repo: repo(ALPHA),
    task: second.clone(),
    epoch: second_epoch.get(),
    closed_issues: vec![],
  };
  world.control(ControlInput::Report(report));
  world.control(ControlInput::Task(TaskControl::Unexclude { repo: repo(ALPHA), task: first.clone() }));
  assert_eq!(world.state(ALPHA, &first), TaskState::Queued);
  let prior_worktree = WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path");
  world.git.set_inspection(
    prior_worktree,
    WorktreeInspection {
      state: WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: true,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_ne!(world.state(ALPHA, &first), TaskState::Escalated, "the prior exit sample still allows the handover");
  assert!(world.lease_epoch(ALPHA, &first).is_some_and(|epoch| epoch > second_epoch), "the task is reassigned");
}

const OTHER_GATE: &str = "acme/aardvark";

fn ready_for_gated_recheck() -> (World, worksteal_runtime::TaskUlid, WorktreeInspection) {
  ready_for_recheck(true)
}

fn ready_for_recheck(gated: bool) -> (World, worksteal_runtime::TaskUlid, WorktreeInspection) {
  let mut world = World::start(&[RepoSpec::claude(OTHER_GATE, 1), RepoSpec::claude(ALPHA, 1)], gated);
  let task = world.enqueue(ALPHA, &[70]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch: world.lease_epoch(ALPHA, &task).unwrap(),
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  }));
  world.control(ControlInput::Pool(PoolControl::RecoverWorker { repo: repo(ALPHA), worker }));
  world.advance(3600);
  world.timer(TimerInput::CooldownSweep);
  let inspection = WorktreeInspection {
    state: WorktreeState::NoPrWithUnpushedLocalDiff,
    unpushed_safe: true,
    inspected_at: TimestampSecs::new(world.now),
    pushed_branch: None,
  };
  world
    .git
    .set_inspection(WorktreePath::parse(&world.dir.path().join("worktrees/child-1")).unwrap(), inspection.clone());
  world.timer(TimerInput::ScheduleRound);
  (world, task, inspection)
}

fn allowed(seq: u64) -> RuntimeInput {
  RuntimeInput::Gate(GateInput::StartGateChecked { repo: repo(ALPHA), seq, verdict: StartGateVerdict::Allowed })
}

fn pending_gated_recheck() -> (World, worksteal_runtime::TaskUlid, RuntimeInput, u64) {
  let (mut world, task, _) = ready_for_gated_recheck();
  let round = handle(&mut world, RuntimeInput::Timer(TimerInput::ScheduleRound));
  let seq = gate_seq(&round).unwrap();
  let pending = handle(&mut world, allowed(seq));
  let [request] = pending.requests.try_into().expect("one reinspection");
  let result = inspection_response(&mut world, request);
  (world, task, result, seq)
}

fn check_other_pool_before_gated_recheck(complete: bool) {
  let (mut world, task, result, old) = pending_gated_recheck();
  let other = world.enqueue(OTHER_GATE, &[71]);
  if !complete {
    world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "busy"));
  }
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(OTHER_GATE, &other).expect("other pool assigned");
  let spawn = format!("spawn:{OTHER_GATE}:{other}:{}", epoch.get());
  assert_eq!(world.outbox_status(&spawn), [if complete { "delivered" } else { "failed_retry" }]);
  let before = world.next_epoch();
  let next = handle(&mut world, result);
  assert_eq!(world.next_epoch(), before, "inspection alone may not commit A");
  if complete {
    let fresh = gate_seq(&next).expect("new gate after B");
    assert_ne!(old, fresh);
    handle(&mut world, allowed(old));
    assert_eq!(world.next_epoch(), before);
    handle(&mut world, allowed(fresh));
    handle(&mut world, allowed(fresh));
    assert_eq!(world.lease_epoch(ALPHA, &task).unwrap().get(), before);
    assert_eq!(world.next_epoch(), before + 1);
  } else {
    assert!(gate_seq(&next).is_none());
    assert!(world.lease_epoch(ALPHA, &task).is_none());
  }
}

#[test]
fn gated_recheck_waits_for_the_other_pools_open_launch() {
  check_other_pool_before_gated_recheck(false);
}

#[test]
fn gated_recheck_needs_new_permission_after_the_other_pool_finishes() {
  check_other_pool_before_gated_recheck(true);
}

#[test]
fn gated_recheck_cannot_use_an_expired_permission() {
  let (mut world, _, result, old) = pending_gated_recheck();
  world.advance(11);
  let before = world.next_epoch();
  let next = handle(&mut world, result);
  assert_eq!(world.next_epoch(), before, "old permission expired");
  let fresh = gate_seq(&next).unwrap();
  assert_ne!(old, fresh);
  world.advance(11);
  handle(&mut world, allowed(fresh));
  assert_eq!(world.next_epoch(), before, "expired reauthorization");
}

#[test]
fn gated_recheck_finishes_once_with_the_synchronous_driver() {
  let (mut world, task, _) = ready_for_gated_recheck();
  let from = world.orca.calls().len();
  let before = world.next_epoch();
  world.timer(TimerInput::ScheduleRound);
  // 割当・再検査後の許可・送信直前の許可を得て一度だけ送る。
  assert_eq!(gate_and_start_calls(&world, from), (3, 1));
  assert_eq!(world.lease_epoch(ALPHA, &task).unwrap().get(), before);
}

#[test]
fn gated_recheck_discards_an_inspection_that_expires_during_reauthorization() {
  let (mut world, _, result, _) = pending_gated_recheck();
  let before = world.next_epoch();
  world.advance(19);
  let next = handle(&mut world, result);
  let fresh = gate_seq(&next).expect("rechecked tree still fresh");
  world.advance(2);
  handle(&mut world, allowed(fresh));
  assert_eq!(world.next_epoch(), before, "fresh permission cannot extend the inspection");
}

#[test]
fn gated_recheck_permission_is_bound_to_the_reinspected_task() {
  let (mut world, task, result, _) = pending_gated_recheck();
  let before = world.next_epoch();
  let next = handle(&mut world, result);
  let fresh = gate_seq(&next).unwrap();
  world.control(ControlInput::Task(TaskControl::Exclude { repo: repo(ALPHA), task }));
  let replacement = world.enqueue(ALPHA, &[72]);
  handle(&mut world, allowed(fresh));
  assert_eq!(world.next_epoch(), before);
  assert!(world.lease_epoch(ALPHA, &replacement).is_none());
}

#[test]
fn gated_recheck_escalates_an_unsafe_tree_without_waiting_for_permission() {
  let (mut world, task, mut input, _) = pending_gated_recheck();
  let before = world.next_epoch();
  let RuntimeInput::Gate(GateInput::WorktreeInspected { result, .. }) = &mut input else {
    panic!("expected a worktree inspection response")
  };
  *result = Err(PortError::new(PortErrorKind::Rejected, "unsafe checkout"));
  let next = handle(&mut world, input);
  assert!(gate_seq(&next).is_none());
  assert_eq!(world.next_epoch(), before);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
}

fn inspection_request(world: &mut World) -> worksteal_runtime::PortRequest {
  let mut round = handle(world, RuntimeInput::Timer(TimerInput::ScheduleRound));
  if let Some(seq) = gate_seq(&round) {
    round = handle(world, allowed(seq));
  }
  assert_eq!(round.requests.len(), 1);
  round.requests.pop().unwrap()
}

fn inspection_response(world: &mut World, request: worksteal_runtime::PortRequest) -> RuntimeInput {
  let driver = worksteal_runtime::SyncDriver::new(world.config_path(), crate::support::env());
  let mut ports = worksteal_runtime::PortBundle {
    github: &mut world.github,
    git: &mut world.git,
    orca: &mut world.orca,
    notifier: &mut world.notifier,
    host: &mut world.host,
  };
  driver.execute(&mut ports, request)
}

fn replaced_confirmation(gated: bool) {
  let (mut world, task, mut inspection) = ready_for_recheck(gated);
  let request = inspection_request(&mut world);
  let path = WorktreePath::parse(&world.dir.path().join("worktrees/child-1")).unwrap();
  inspection.state = WorktreeState::NoPrClean;
  world.git.set_inspection(path.clone(), inspection.clone());
  let delayed = inspection_response(&mut world, request);
  world.advance(21);
  inspection.state = WorktreeState::NoPrWithUnpushedLocalDiff;
  inspection.inspected_at = TimestampSecs::new(world.now);
  world.git.set_inspection(path.clone(), inspection);
  let first_request = inspection_request(&mut world);
  let first_result = inspection_response(&mut world, first_request);
  handle(&mut world, first_result.clone());
  let request = inspection_request(&mut world);
  let current = inspection_response(&mut world, request);
  let before = world.next_epoch();
  let ignored = handle(&mut world, delayed);
  assert_eq!(world.next_epoch(), before, "delayed Clean consumed the replacement confirmation");
  assert!(ignored.requests.is_empty(), "delayed Clean started a new gate inquiry");
  assert!(handle(&mut world, first_result).requests.is_empty(), "duplicate of the fresh initial response");
  assert_eq!(world.next_epoch(), before);
  let mut other_tree = current.clone();
  let RuntimeInput::Gate(GateInput::WorktreeInspected { worktree, .. }) = &mut other_tree else {
    panic!("expected a worktree inspection response")
  };
  *worktree = WorktreePath::parse(&world.dir.path().join("other-tree")).unwrap();
  assert!(handle(&mut world, other_tree).requests.is_empty());
  let mut other_task = current.clone();
  let RuntimeInput::Gate(GateInput::WorktreeInspected { task: target, .. }) = &mut other_task else {
    panic!("expected a worktree inspection response")
  };
  *target = worksteal_runtime::TaskUlid::parse("00000000000000000000000000").unwrap();
  assert!(handle(&mut world, other_task).requests.is_empty());
  let mut stale = current.clone();
  let RuntimeInput::Gate(GateInput::WorktreeInspected { result: Ok(inspection), .. }) = &mut stale else {
    panic!("expected a worktree inspection response")
  };
  inspection.inspected_at = TimestampSecs::new(world.now - 21);
  assert!(handle(&mut world, stale).requests.is_empty());
  assert_eq!(world.next_epoch(), before);
  let next = handle(&mut world, current.clone());
  assert!(handle(&mut world, current).requests.is_empty());
  if gated {
    handle(&mut world, allowed(gate_seq(&next).expect("fresh gate")));
  }
  assert_eq!(world.lease_epoch(ALPHA, &task).unwrap().get(), before);
  assert_eq!(world.next_epoch(), before + 1);
  let (_, shell) = worksteal_runtime::ReadOnlySnapshot::load(&world.db_path()).unwrap();
  let assignments: Vec<_> = shell
    .outbox
    .iter()
    .filter_map(|row| match &row.payload {
      | worksteal_runtime::OutboxPayload::Launch(order) => Some(&order.launch.worktree),
      | _ => None,
    })
    .collect();
  assert_eq!(assignments, [&worksteal_runtime::WorktreeAssignment::Existing(path)]);
}

#[test]
fn inspection_reply_open_round_ignores_replaced_confirmation() {
  replaced_confirmation(false);
}

#[test]
fn inspection_reply_gated_round_ignores_replaced_confirmation() {
  replaced_confirmation(true);
}

struct GateClock(std::cell::RefCell<worksteal_runtime::FakeClock>);

impl worksteal_runtime::ClockPort for GateClock {
  fn now_secs(&self) -> TimestampSecs {
    self.0.borrow().now_secs()
  }
  fn now_millis(&self) -> u64 {
    self.0.borrow().now_millis()
  }
}

fn timed_reauthorization(seconds: u64, assignments: u64) {
  use worksteal_runtime::{ClockPort, FakeClock, PortBundle, SyncDriver};
  let (mut world, _, result, _) = pending_gated_recheck();
  let requests = handle(&mut world, result).requests;
  assert!(matches!(requests.as_slice(), [worksteal_runtime::PortRequest::CheckStartGate { .. }]));
  let driver = SyncDriver::new(world.config_path(), crate::support::env());
  let now = TimestampSecs::new(world.now);
  let clock = GateClock(std::cell::RefCell::new(FakeClock::new(now)));
  let before = world.next_epoch();
  let rows = world.outbox();
  let notices = world.notifier.delivered().len();
  let starts = started_keys(&world).len();
  let mut ports = PortBundle {
    github: &mut world.github,
    git: &mut world.git,
    orca: &mut world.orca,
    notifier: &mut world.notifier,
    host: &mut world.host,
  };
  let mut calls = 0;
  let report = driver.resume_until(world.core.as_mut().unwrap(), &mut ports, &clock, requests, &mut || {
    calls += 1;
    if calls == 2 {
      // The stop probe runs once before the gate and once after it returns.
      clock.0.borrow_mut().advance_secs(seconds);
    }
    false
  });
  assert!(report.fatal.is_none());
  assert_eq!(clock.now_secs().get(), now.get() + seconds);
  assert_eq!(world.next_epoch() - before, assignments);
  assert_eq!(started_keys(&world).len() - starts, assignments as usize);
  if assignments == 0 {
    assert_eq!(world.outbox(), rows, "no interrupt, notice, or launch was enqueued");
    assert_eq!(world.notifier.delivered().len(), notices);
  }
}

#[test]
fn inspection_reply_gate_after_one_second_assigns_once() {
  timed_reauthorization(1, 1);
}

#[test]
fn inspection_reply_gate_after_twenty_five_seconds_has_no_side_effects() {
  timed_reauthorization(25, 0);
}

#[test]
fn expired_inspection_error_escalates_only_the_matching_confirmation() {
  let (mut world, task, _) = ready_for_recheck(false);
  let old = inspection_request(&mut world);
  world.git.fail_next_inspect(PortError::new(PortErrorKind::Unavailable, "old request"));
  let old_error = inspection_response(&mut world, old);
  world.advance(21);
  let first = inspection_request(&mut world);
  let path = WorktreePath::parse(&world.dir.path().join("worktrees/child-1")).unwrap();
  world.git.set_inspection(
    path,
    WorktreeInspection {
      state: WorktreeState::NoPrWithUnpushedLocalDiff,
      unpushed_safe: true,
      inspected_at: TimestampSecs::new(world.now),
      pushed_branch: None,
    },
  );
  let first = inspection_response(&mut world, first);
  handle(&mut world, first);
  let current = inspection_request(&mut world);
  world.git.fail_next_inspect(PortError::new(PortErrorKind::Unavailable, "current request"));
  let error = inspection_response(&mut world, current);
  let before = world.next_epoch();
  world.control(ControlInput::Pool(PoolControl::Pause { repo: repo(ALPHA) }));
  world.advance(21);
  handle(&mut world, old_error);
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued);
  handle(&mut world, error);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  assert_eq!(world.next_epoch(), before);
}

#[test]
fn initial_inspection_error_escalates_before_a_delayed_assignment() {
  let (mut world, task, _) = ready_for_recheck(false);
  world.advance(21);
  let initial = inspection_request(&mut world);
  world.git.fail_next_inspect(PortError::new(PortErrorKind::Unavailable, "initial inspection failed"));
  let error = inspection_response(&mut world, initial);
  world.advance(21);
  let before = world.next_epoch();
  handle(&mut world, error);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  world.advance(21);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
  assert_eq!(world.next_epoch(), before);
}

#[test]
fn expired_inspection_request_cannot_assign_even_with_a_new_success_timestamp() {
  let (mut world, task, mut inspection) = ready_for_recheck(false);
  let request = inspection_request(&mut world);
  let before = world.next_epoch();
  world.advance(21);
  inspection.inspected_at = TimestampSecs::new(world.now);
  world.git.set_inspection(WorktreePath::parse(&world.dir.path().join("worktrees/child-1")).unwrap(), inspection);
  let success = inspection_response(&mut world, request);
  handle(&mut world, success);
  assert_eq!(world.state(ALPHA, &task), TaskState::Queued);
  assert_eq!(world.next_epoch(), before);
}

#[test]
fn waiting_for_merged_closures_with_another_tasks_issue() {
  let mut w = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let main = w.enqueue(ALPHA, &[261, 262]);
  w.timer(TimerInput::ScheduleRound);
  link_pr(&mut w, &main, 360);
  webhook(&mut w, 90, 360, ObservedGitHubState::InMergeQueue);
  let other = w.enqueue(ALPHA, &[999]);
  let snapshot = |at, last_closed| RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(at),
    issues: [(261, true), (262, last_closed), (999, false)]
      .into_iter()
      .map(|(n, closed)| IssueSnapshot {
        number: issue(n),
        closed,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: TimestampSecs::new(at),
      })
      .collect(),
    pull_requests: vec![PullRequestSnapshot {
      number: pr(360),
      state: ObservedGitHubState::Merged,
      closing_issues: vec![issue(261), issue(262)],
      head_ref_name: None,
      updated_at: TimestampSecs::new(at),
    }],
  };
  w.github.put_repo(snapshot(w.now, false));
  webhook(&mut w, 91, 360, ObservedGitHubState::Merged);
  assert_eq!(w.state(ALPHA, &main), TaskState::AwaitingIssueClose);
  w.advance(1);
  w.github.put_repo(snapshot(w.now, true));
  let notification = RuntimeInput::Observation(ObservationInput::WebhookReceived(WebhookDelivery {
    delivery_id_hash: 92,
    received_at: TimestampSecs::new(w.now),
    event: WebhookEvent::Reconcile {
      repo: repo(ALPHA),
      pr: Some(pr(360)),
      issues: vec![issue(261), issue(262), issue(999)],
    },
  }));
  w.drive(notification.clone());
  assert_eq!(w.state(ALPHA, &main), TaskState::Completed);
  assert_eq!(w.task(ALPHA, &other).last_github_updated_at, Some(TimestampSecs::new(w.now)));
  let calls = w.github.calls().len();
  w.boot();
  w.drive(notification);
  assert_eq!(w.github.calls().len(), calls);
  assert_eq!(w.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn issue_closure_requires_a_merge_for_a_task_still_in_the_queue() {
  let mut w = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = w.enqueue(ALPHA, &[7]);
  w.timer(TimerInput::ScheduleRound);
  link_pr(&mut w, &task, 42);
  webhook(&mut w, 81, 42, ObservedGitHubState::InMergeQueue);
  w.advance(1);
  let at = TimestampSecs::new(w.now);
  let snapshot = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: at,
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: true,
      updated_at: at,
      parent: None,
      blocked_by: vec![],
      excluded_by_label: false,
      is_bug: false,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(42),
      closing_issues: vec![issue(7)],
      state: ObservedGitHubState::Open,
      updated_at: at,
      head_ref_name: None,
    }],
  };
  w.github.put_repo(snapshot.clone());
  w.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snapshot)));
  assert_eq!(w.state(ALPHA, &task), TaskState::InMergeQueue);
  w.advance(1);
  w.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(w.now),
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: true,
      updated_at: at,
      parent: None,
      blocked_by: vec![],
      excluded_by_label: false,
      is_bug: false,
    }],
    pull_requests: vec![],
  });
  webhook(&mut w, 82, 42, ObservedGitHubState::Merged);
  w.boot();
  assert_eq!(w.state(ALPHA, &task), TaskState::Completed);
}
