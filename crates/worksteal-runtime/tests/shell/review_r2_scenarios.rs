//! 独立再レビュー r2（RR37-001・RR37-002）と CodeRabbit の指摘の回帰試験。

use worksteal_domain::{EjectionReason, ObservedGitHubState, PrNumber, TaskState, TimestampSecs, WorktreeState};
use worksteal_runtime::{
  ConfigInput, ControlInput, ControlReply, FatalError, GitCall, IssueSnapshot, ObservationInput, OrcaCall, PoolControl,
  PortBundle, PortError, PortErrorKind, PortRequest, PullRequestSnapshot, ReadOnlySnapshot, RepoSnapshot,
  ReportControl, RuntimeEnvelope, RuntimeInput, RuntimeOutputs, StartGateVerdict, SyncDriver, TaskControl,
  TaskSnapshot, TaskUlid, TimerInput, WebhookDelivery, WebhookEvent, WorktreeInspection, WorktreePath, build_dry_run,
};

use crate::support::{RepoSpec, World, config_yaml, env, issue, repo};

const ALPHA: &str = "acme/alpha";
const BETA: &str = "acme/beta";

fn pr(n: u64) -> PrNumber {
  PrNumber::new(n).expect("pr")
}

fn handle(world: &mut World, input: RuntimeInput) -> RuntimeOutputs {
  let now = TimestampSecs::new(world.now);
  world.core.as_mut().expect("core").handle(RuntimeEnvelope { now, input })
}

fn gate_asked(out: &RuntimeOutputs, name: &str) -> bool {
  out.requests.iter().any(|request| matches!(request, PortRequest::CheckStartGate { repo: r, .. } if *r == repo(name)))
}

fn webhook(world: &mut World, id: u64, pr_number: u64, state: ObservedGitHubState, at: u64) {
  let delivery = WebhookDelivery {
    delivery_id_hash: id,
    received_at: TimestampSecs::new(world.now),
    event: WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(pr_number), state, at: TimestampSecs::new(at) },
  };
  let report = world.drive(RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)));
  assert!(report.fatal.is_none(), "{:?}", report.fatal);
}

fn link_pr(world: &mut World, task: &TaskUlid, pr_number: u64) {
  let epoch = world.lease_epoch(ALPHA, task).expect("leased").get();
  let report = ReportControl::ReportStatus { repo: repo(ALPHA), task: task.clone(), epoch, pr: Some(pr(pr_number)) };
  world.control(ControlInput::Report(report));
}

fn open_issue(n: u64, updated_at: u64) -> IssueSnapshot {
  IssueSnapshot {
    number: issue(n),
    closed: false,
    is_bug: false,
    excluded_by_label: false,
    parent: None,
    blocked_by: Vec::new(),
    updated_at: TimestampSecs::new(updated_at),
  }
}

fn pull_request(n: u64, closing: &[u64], state: ObservedGitHubState, updated_at: u64) -> PullRequestSnapshot {
  PullRequestSnapshot {
    head_ref_name: None,
    number: pr(n),
    closing_issues: closing.iter().map(|i| issue(*i)).collect(),
    state,
    updated_at: TimestampSecs::new(updated_at),
  }
}

fn requeue_with_prior(world: &mut World, task: &TaskUlid) {
  let action = worksteal_domain::RequestedAction::Restricted(worksteal_domain::RestrictedAction::ForcePush);
  world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(ALPHA), task: task.clone(), action }));
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(ALPHA), task: task.clone() }));
  assert_eq!(world.state(ALPHA, task), TaskState::Queued);
}

fn inspection(world: &World, state: WorktreeState, pushed_branch: Option<&str>) -> WorktreeInspection {
  WorktreeInspection {
    state,
    unpushed_safe: false,
    inspected_at: TimestampSecs::new(world.now),
    pushed_branch: pushed_branch.map(str::to_string),
  }
}

fn prior_worktree(world: &World) -> WorktreePath {
  WorktreePath::parse(&world.dir.path().join("worktrees").join("child-1")).expect("path")
}

fn inspections(world: &World) -> usize {
  world.git.calls().iter().filter(|c| matches!(c, GitCall::Inspect(_))).count()
}

/// RR37-001：巡回の間隔が `tick_interval_sec + 1` 秒でも、前の巡で要求した検査の結果で D3 の再割当が確定する。
#[test]
fn rr37_001_inspection_survives_a_round_interval_just_over_the_tick() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  requeue_with_prior(&mut world, &task);
  let found = inspection(&world, WorktreeState::HasExistingPr { pr_number: pr(80) }, None);
  world.git.set_inspection(prior_worktree(&world), found);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(inspections(&world), 1);
  let before = world.next_epoch();
  for round in 0..3 {
    world.advance(11);
    world.timer(TimerInput::ScheduleRound);
    if world.next_epoch() > before {
      assert_eq!(round, 0, "the inspection of the previous round is consumed in the next round");
      break;
    }
  }
  assert_eq!(world.next_epoch(), before + 1, "the reassignment is committed");
  assert_eq!(inspections(&world), 1, "no re-inspection inside the 2-round window");
}

/// RR37-001：2 巡分（`2 * tick_interval_sec`）を過ぎた検査は捨てて検査し直す。
#[test]
fn rr37_001_inspection_older_than_two_rounds_is_redone() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  requeue_with_prior(&mut world, &task);
  let found = inspection(&world, WorktreeState::HasExistingPr { pr_number: pr(80) }, None);
  world.git.set_inspection(prior_worktree(&world), found);
  world.timer(TimerInput::ScheduleRound);
  world.advance(21);
  let fresh = inspection(&world, WorktreeState::HasExistingPr { pr_number: pr(80) }, None);
  world.git.set_inspection(prior_worktree(&world), fresh);
  let before = world.next_epoch();
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(inspections(&world), 2, "a result older than two rounds is discarded and inspected again");
  assert_eq!(world.next_epoch(), before, "no epoch is issued on a stale inspection");
}

/// RR37-002：dry-run の核は、ポート要求を出す入力のどれを流しても要求を 1 つも出さない。
#[test]
fn rr37_002_dry_run_core_emits_no_request_for_any_input() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  let task = world.enqueue(ALPHA, &[261]);
  let queued = world.enqueue(ALPHA, &[262]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 360);
  link_pr(&mut world, &queued, 361);
  let now = world.now;
  webhook(&mut world, 1, 360, ObservedGitHubState::InMergeQueue, now);
  webhook(&mut world, 2, 360, ObservedGitHubState::Merged, now);
  webhook(&mut world, 3, 361, ObservedGitHubState::InMergeQueue, now);
  assert_eq!(world.state(ALPHA, &task), TaskState::AwaitingIssueClose);
  assert_eq!(world.state(ALPHA, &queued), TaskState::InMergeQueue);

  let (input, shell) = ReadOnlySnapshot::load(&world.db_path()).expect("read-only snapshot");
  let config = world.core().view().config().clone();
  let mut core = build_dry_run(input, shell, config).expect("dry-run core");
  let malformed = || {
    RuntimeInput::Observation(ObservationInput::FetchFailed {
      repo: repo(ALPHA),
      task: Some(queued.clone()),
      error: PortError::new(PortErrorKind::Malformed, "bad"),
    })
  };
  let reconcile = WebhookDelivery {
    delivery_id_hash: 99,
    received_at: TimestampSecs::new(world.now),
    event: WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(360)), issues: vec![issue(261)] },
  };
  let inputs = vec![
    RuntimeInput::Config(ConfigInput::ReloadRequested),
    RuntimeInput::Timer(TimerInput::IssueCloseSweep),
    RuntimeInput::Observation(ObservationInput::WebhookReceived(reconcile)),
    malformed(),
    malformed(),
    malformed(),
  ];
  for input in inputs {
    let label = format!("{input:?}");
    let out = core.handle(RuntimeEnvelope { now: TimestampSecs::new(world.now), input });
    assert!(out.fatal.is_none(), "{label}: {:?}", out.fatal);
    assert!(out.requests.is_empty(), "{label} emitted {:?}", out.requests);
  }
}

#[test]
fn handover_recheck_uses_new_child_when_unpushed_changes_are_resolved() {
  use worksteal_runtime::WorktreeBase;
  for (state, branch, expected) in [
    (WorktreeState::NoPrClean, None, WorktreeBase::DefaultBranch),
    (WorktreeState::NoPrWithPushedBranch, Some("feature/task"), WorktreeBase::PushedBranch("feature/task".into())),
  ] {
    let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
    let task = world.enqueue(ALPHA, &[5]);
    world.timer(TimerInput::ScheduleRound);
    requeue_with_prior(&mut world, &task);
    let prior = prior_worktree(&world);
    let first =
      WorktreeInspection { unpushed_safe: true, ..inspection(&world, WorktreeState::NoPrWithUnpushedLocalDiff, None) };
    world.git.set_inspection(prior.clone(), first);
    world.timer(TimerInput::ScheduleRound);
    let latest = inspection(&world, state, branch);
    world.git.set_inspection(prior, latest);
    let before = world.git.calls().len();
    world.timer(TimerInput::ScheduleRound);
    let bases: Vec<_> = world.git.calls()[before..]
      .iter()
      .filter_map(|call| match call {
        | GitCall::PrepareChild(plan) => Some(&plan.base),
        | _ => None,
      })
      .collect();
    assert_eq!(bases, [&expected]);
    assert_eq!(world.orca.distinct_starts(), 2);
  }
}

/// CodeRabbit（`assignment.rs`）：push 済みブランチからの続行は、検査で見つけたブランチの実名から子作業ツリーを作る。
#[test]
fn pushed_branch_handover_uses_the_inspected_branch() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  requeue_with_prior(&mut world, &task);
  let found = inspection(&world, WorktreeState::NoPrWithPushedBranch, Some("feature/task"));
  world.git.set_inspection(prior_worktree(&world), found);
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  let bases: Vec<_> = world
    .git
    .calls()
    .iter()
    .filter_map(|c| match c {
      | GitCall::PrepareChild(plan) => Some(plan.base.clone()),
      | _ => None,
    })
    .collect();
  assert_eq!(bases.last(), Some(&worksteal_runtime::WorktreeBase::PushedBranch("feature/task".to_string())));
}

/// CodeRabbit（`assignment.rs`）：push 済みと検査したのにブランチ名が分からなければ、名前を作らずにエスカレーションする。
#[test]
fn pushed_branch_without_a_name_is_escalated() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  requeue_with_prior(&mut world, &task);
  let found = inspection(&world, WorktreeState::NoPrWithPushedBranch, None);
  world.git.set_inspection(prior_worktree(&world), found);
  let before = world.next_epoch();
  world.timer(TimerInput::ScheduleRound);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.next_epoch(), before);
  assert_eq!(world.state(ALPHA, &task), TaskState::Escalated);
}

/// CodeRabbit（`observation_mapping.rs:124`）：Issue だけの観測の時刻で、後から届く PR のマージを古い扱いにしない。
#[test]
fn an_issue_timestamp_does_not_make_a_later_pr_merge_stale() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[3]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 30);
  let base = world.now;
  let issues_only = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(base),
    issues: vec![open_issue(3, base + 300)],
    pull_requests: Vec::new(),
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(issues_only)));
  world.advance(400);
  for (issue_time, expected) in [(260, TaskState::AwaitingIssueClose), (301, TaskState::Completed)] {
    let mut closed = open_issue(3, base + issue_time);
    closed.closed = true;
    let merged = TaskSnapshot {
      fetch_started_at: TimestampSecs::new(world.now),
      issues: vec![closed],
      pull_request: Some(pull_request(30, &[3], ObservedGitHubState::Merged, base + 250)),
      closed_unmerged_pr: None,
    };
    let input = ObservationInput::TaskSnapshotFetched { repo: repo(ALPHA), task: Some(task.clone()), snapshot: merged };
    world.drive(RuntimeInput::Observation(input));
    assert_eq!(
      world.state(ALPHA, &task),
      expected,
      "the PR merge at 250 remains valid and closure follows the Issue clock"
    );
  }
}

/// CodeRabbit（`observation_step.rs:179`）：Webhook の順序はペイロードの `at` で数える。受信が遅れても、取りこぼした
/// マージ（`at` より後で受信時刻より前）がポーリングで届けば適用する。
#[test]
fn webhook_ordering_uses_the_payload_time() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[3]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 30);
  let base = world.now;
  world.advance(200);
  webhook(&mut world, 1, 30, ObservedGitHubState::InMergeQueue, base + 100);
  assert_eq!(world.state(ALPHA, &task), TaskState::InMergeQueue);
  world.advance(10);
  let mut closed = open_issue(3, base + 150);
  closed.closed = true;
  let poll = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(world.now),
    issues: vec![closed],
    pull_requests: vec![pull_request(30, &[3], ObservedGitHubState::Merged, base + 150)],
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(poll)));
  assert_eq!(world.state(ALPHA, &task), TaskState::Completed, "the merge at 150 is newer than the queue entry at 100");
}

/// CodeRabbit（`observation_step.rs:220`）：脱落の Webhook も受信の障壁を残す。受信より前に始めた遅いポーリングの
/// `InMergeQueue` で `Cooldown` から戻さない。
#[test]
fn ejection_webhook_records_the_receipt_barrier() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[3]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 30);
  let base = world.now;
  webhook(&mut world, 1, 30, ObservedGitHubState::InMergeQueue, base);
  world.advance(30);
  webhook(&mut world, 2, 30, ObservedGitHubState::Ejected(EjectionReason::CiFailed), base + 25);
  assert_eq!(world.state(ALPHA, &task), TaskState::Cooldown);
  let late_poll = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(base + 20),
    issues: vec![open_issue(3, base)],
    pull_requests: vec![pull_request(30, &[3], ObservedGitHubState::InMergeQueue, base + 28)],
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(late_poll)));
  assert_eq!(world.state(ALPHA, &task), TaskState::Cooldown, "a poll started before the webhook receipt is stale");
}

/// CodeRabbit（`outbox_step.rs:26`）：起動した後で `record_start` だけが失敗した命令は、リースが外れても
/// 起動の記録だけを出し直す（起動はし直さず、`Superseded` で記録の義務を捨てない）。
#[test]
fn record_start_is_retried_after_the_lease_ends() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  let task = world.enqueue(ALPHA, &[1]);
  world.orca.fail_next_record(PortError::new(PortErrorKind::Unavailable, "ledger busy"));
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased").get();
  let report = ReportControl::ReportComplete { repo: repo(ALPHA), task: task.clone(), epoch, closed_issues: vec![] };
  world.control(ControlInput::Report(report));
  assert_eq!(world.lease_epoch(ALPHA, &task), None, "the lease ended before the retry");
  world.advance(60);
  world.timer(TimerInput::OutboxDue);
  let calls = world.orca.calls();
  let starts = calls.iter().filter(|c| matches!(c, OrcaCall::Start(_))).count();
  let records = calls.iter().filter(|c| matches!(c, OrcaCall::RecordStart(_))).count();
  assert_eq!((starts, records), (1, 2), "only the record is retried");
  assert_eq!(world.outbox_status(&format!("spawn:{ALPHA}:{task}:{epoch}")), vec!["delivered"]);
}

/// CodeRabbit（`report_step.rs:54`）：`i64` に入らない世代の拒否も監査を残して `Rejected` を返し、`fatal` にしない。
#[test]
fn an_out_of_range_epoch_is_rejected_without_a_fatal_error() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[1]);
  world.timer(TimerInput::ScheduleRound);
  let before = world.audit_count("TransitionRejected");
  let report = world.control(ControlInput::Report(ReportControl::VerifyEpoch {
    repo: repo(ALPHA),
    task: task.clone(),
    epoch: u64::MAX,
  }));
  assert!(report.fatal.is_none(), "{:?}", report.fatal);
  assert!(matches!(report.replies.as_slice(), [ControlReply::Rejected(_)]), "{:?}", report.replies);
  assert_eq!(world.audit_count("TransitionRejected"), before + 1);
  let summary: String = world
    .raw()
    .query_row(
      "SELECT summary FROM audit_events WHERE event_type = 'TransitionRejected' AND epoch IS NULL ORDER BY id DESC",
      [],
      |row| row.get(0),
    )
    .expect("audit row");
  assert!(summary.contains(&u64::MAX.to_string()), "{summary}");
}

/// CodeRabbit（`schedule_round.rs:74`）：再読込でゲート対象でなくなったプールの問い合わせは捨て、他のゲート対象の
/// プールが問い合わせられるようにする。
#[test]
fn gate_inquiry_of_a_pool_that_left_the_gate_is_dropped_on_reload() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::claude(BETA, 1)], true);
  world.enqueue(ALPHA, &[1]);
  world.enqueue(BETA, &[2]);
  let first = handle(&mut world, RuntimeInput::Timer(TimerInput::ScheduleRound));
  assert!(gate_asked(&first, ALPHA), "{:?}", first.requests);
  let yaml = config_yaml(&world.db_path(), &[RepoSpec::new(ALPHA, 1), RepoSpec::claude(BETA, 1)], true);
  world.rewrite_config(&yaml);
  let reload = world.drive(RuntimeInput::Config(ConfigInput::ReloadRequested));
  assert!(reload.replies.iter().any(|r| matches!(r, ControlReply::Reloaded(..))), "{:?}", reload.replies);
  let next = handle(&mut world, RuntimeInput::Timer(TimerInput::ScheduleRound));
  assert!(gate_asked(&next, BETA), "the remaining gated pool asks the gate: {:?}", next.requests);
}

/// CodeRabbit（`schedule_round.rs:78`）：一時停止中のゲート対象のプールは問い合わせ枠を取らない。
#[test]
fn paused_gated_pool_does_not_take_the_gate() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::claude(BETA, 1)], true);
  world.enqueue(ALPHA, &[1]);
  let beta_task = world.enqueue(BETA, &[2]);
  world.control(ControlInput::Pool(PoolControl::Pause { repo: repo(ALPHA) }));
  world.orca.set_gate(repo(BETA), StartGateVerdict::Allowed);
  world.timer(TimerInput::ScheduleRound);
  assert!(world.lease_epoch(BETA, &beta_task).is_some(), "the eligible gated pool is assigned in the first round");
}

/// CodeRabbit（`sync_driver.rs:43`）：時刻が戻った入力でも、核は受け取った最大の時刻で再試行の予定を立てる。
#[test]
fn a_regressing_clock_does_not_pull_the_retry_earlier() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[1]);
  world.advance(100);
  world.timer(TimerInput::OutboxDue);
  let reached = world.now;
  world.now -= 10;
  world.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "orca is busy"));
  world.timer(TimerInput::ScheduleRound);
  let next_at: i64 = world
    .raw()
    .query_row("SELECT next_at FROM outbox_entries WHERE status = 'failed_retry'", [], |row| row.get(0))
    .expect("retry row");
  assert_eq!(next_at, i64::try_from(reached + 5).expect("time"), "the backoff starts from the latest accepted time");
}

/// CodeRabbit（`sync_driver.rs:48`）：入力の上限に達して処理していない結果が残れば、捨てて正常終了せずに `fatal` を
/// 返す。配送中で残った行は再起動の復旧で出し直す。
#[test]
fn step_limit_with_pending_results_is_fatal() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[1]);
  let driver = SyncDriver::new(world.config_path(), env()).with_step_limit(1);
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut world.orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let clock = worksteal_runtime::FakeClock::new(TimestampSecs::new(world.now));
  let input = RuntimeInput::Timer(TimerInput::ScheduleRound);
  let report = driver.drive(world.core.as_mut().expect("core"), &mut ports, &clock, input);
  assert!(
    matches!(report.fatal, Some(FatalError::StepLimitExceeded { pending: 1 })),
    "the unprocessed launch result is reported: {:?}",
    report.fatal
  );
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased").get();
  let launch = format!("spawn:{ALPHA}:{task}:{epoch}");
  assert_eq!(world.outbox_status(&launch), vec!["in_flight"]);
  world.boot();
  assert_eq!(world.outbox_status(&launch), vec!["delivered"], "restart recovery delivers the row again");
}

#[test]
fn a_run_change_preserves_record_start_before_another_repository_passes_the_gate() {
  use worksteal_runtime::{LaunchReconciliation, SqliteStore};
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::claude(BETA, 1)], true);
  SqliteStore::open(&world.db_path(), 1000).expect("store").bind_orca_run("old_run").expect("bind");
  let task = world.enqueue(ALPHA, &[1]);
  world.orca.fail_next_record(PortError::new(PortErrorKind::Unavailable, "ledger busy"));
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task).expect("leased").get();
  world.control(ControlInput::Report(ReportControl::ReportComplete {
    repo: repo(ALPHA),
    task: task.clone(),
    epoch,
    closed_issues: vec![],
  }));
  world.control(ControlInput::Pool(PoolControl::Pause { repo: repo(ALPHA) }));
  world.enqueue(BETA, &[2]);
  world.core = None;
  {
    let mut store = SqliteStore::open(&world.db_path(), 1000).expect("offline store");
    let hash = store.load_shell().unwrap().config_hash;
    let (_, rows) = store
      .acknowledge_orca_run(
        ("new_run", &hash),
        TimestampSecs::new(world.now),
        |old, _, prior| {
          assert_eq!(old, Some("old_run"));
          Ok(LaunchReconciliation::Exited {
            dispatch: prior.dispatch.clone().expect("confirmed old worker"),
            worktree: prior.worktree.clone().expect("known tree"),
          })
        },
        &mut |_, _, _| Ok(worksteal_runtime::StopReconciliation::Absent),
      )
      .expect("acknowledged");
    assert!(rows[0].record_start_pending);
    let (_, rows) = store
      .acknowledge_orca_run(
        ("third_run", &hash),
        TimestampSecs::new(world.now),
        |_, _, _| Err(worksteal_runtime::StoreError::RecoveryHeld("the intermediate run has no worker".into())),
        &mut |_, _, _| Ok(worksteal_runtime::StopReconciliation::Absent),
      )
      .expect("already verified exit, only gate record remains");
    assert!(rows[0].record_start_pending);
  }
  world.boot();
  let before = world.orca.calls().len();
  world.timer(TimerInput::ScheduleRound);
  assert!(!world.orca.calls()[before..].iter().any(|c| matches!(c, OrcaCall::Gate(_) | OrcaCall::Start(_))));
  world.advance(60);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.orca.distinct_starts(), 1);
  assert_eq!(world.outbox_status(&format!("spawn:{ALPHA}:{task}:{epoch}")), vec!["delivered"]);
  world.timer(TimerInput::ScheduleRound);
  assert_eq!(world.orca.distinct_starts(), 2);
}
