//! 6 ポートの決定論フェイクの冪等性・台本・呼び出し記録。

use std::path::Path;

use worksteal_domain::{
  EscalationReason, FencingEpoch, IssueNumber, ObservedGitHubState, OrcaWorkerStatus, Permille, PrNumber,
  TimestampSecs, WorktreeState,
};
use worksteal_runtime::{
  ChildWorktreePlan, ClockPort, DispatchId, FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier,
  FakeOrca, GateDenial, GitCall, GitHubCall, GitHubPort, GitWorktreePort, HostBudgetPort, HostBudgetSample, HostCall,
  IdempotencyKey, IssueSnapshot, LieutenantMessage, LieutenantNotice, LieutenantNotifierPort, ModelName, OrcaCall,
  OrcaPort, OrcaStatusPort, OrcaStatusSample, PortBundle, PortError, PortErrorKind, PullRequestSnapshot, RepoId,
  RepoSnapshot, StartGateVerdict, TaskSnapshotRequest, TaskUlid, WorkerId, WorkerLaunch, WorktreeActivity,
  WorktreeAssignment, WorktreeBase, WorktreeInspection, WorktreePath,
};

const ULID: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

fn repo() -> RepoId {
  RepoId::parse("ideo-plus/worksteal").expect("repo")
}

fn key(text: &str) -> IdempotencyKey {
  IdempotencyKey::parse(text).expect("key")
}

fn epoch(raw: u64) -> FencingEpoch {
  FencingEpoch::new(raw).expect("epoch")
}

fn path(text: &str) -> WorktreePath {
  WorktreePath::parse(Path::new(text)).expect("path")
}

fn plan(raw_epoch: u64) -> ChildWorktreePlan {
  ChildWorktreePlan {
    repo: repo(),
    base: WorktreeBase::DefaultBranch,
    task: TaskUlid::parse(ULID).expect("ulid"),
    epoch: epoch(raw_epoch),
  }
}

fn launch(idempotency_key: &str) -> WorkerLaunch {
  WorkerLaunch {
    issues: Vec::new(),
    pr: None,
    repo: repo(),
    orca_repo_id: "repo-1".to_string(),
    worker: WorkerId::parse("worker-1").expect("worker"),
    task: TaskUlid::parse(ULID).expect("ulid"),
    epoch: epoch(1),
    resume: false,
    model: ModelName::parse("claude-opus").expect("model"),
    worktree: WorktreeAssignment::NewChild(plan(1)),
    idempotency_key: key(idempotency_key),
  }
}

fn message(idempotency_key: &str) -> LieutenantMessage {
  LieutenantMessage {
    channel: None,
    idempotency_key: key(idempotency_key),
    repo: repo(),
    target_bot: "lieutenant".to_string(),
    body: LieutenantNotice::Escalated {
      task: TaskUlid::parse(ULID).expect("ulid"),
      reason: EscalationReason::UnpushedDiffUnsafe,
      pr: None,
      unclosed_issues: Vec::new(),
      worktree: None,
    },
  }
}

fn unavailable() -> PortError {
  PortError::new(PortErrorKind::Unavailable, "scripted")
}

fn sample() -> HostBudgetSample {
  HostBudgetSample {
    kern_num_files_ratio: Permille::new(120).expect("permille"),
    active_lean_builds: 1,
    active_apalache_runs: 0,
  }
}

#[test]
fn orca_start_is_idempotent_per_key_and_counts_semantic_starts() {
  let mut orca = FakeOrca::new();
  let first = orca.start_worker(&launch("spawn:a")).expect("start");
  let again = orca.start_worker(&launch("spawn:a")).expect("restart");
  let other = orca.start_worker(&launch("spawn:b")).expect("other");
  assert_eq!(first, again);
  assert_ne!(first, other);
  assert_eq!(orca.distinct_starts(), 2);
  assert_eq!(orca.calls().iter().filter(|c| matches!(c, OrcaCall::Start(_))).count(), 3);
  assert_eq!(orca.dispatch_for(&key("spawn:a")), Some(&first));
}

#[test]
fn orca_retry_after_lost_response_returns_the_dispatch_already_started() {
  let mut orca = FakeOrca::new();
  orca.lose_next_start_response();
  let lost = orca.start_worker(&launch("spawn:a")).expect_err("response lost");
  assert!(lost.is_retryable());
  assert_eq!(orca.distinct_starts(), 1);
  let retried = orca.start_worker(&launch("spawn:a")).expect("retry");
  assert_eq!(orca.dispatch_for(&key("spawn:a")), Some(&retried));
  assert_eq!(orca.distinct_starts(), 1);
}

#[test]
fn orca_failed_start_issues_nothing() {
  let mut orca = FakeOrca::new();
  orca.fail_next_start(PortError::new(PortErrorKind::Rejected, "no"));
  assert_eq!(orca.start_worker(&launch("spawn:a")).map_err(|e| e.kind()), Err(PortErrorKind::Rejected));
  assert_eq!(orca.distinct_starts(), 0);
}

#[test]
fn orca_gate_status_and_stop_follow_the_script() {
  let mut orca = FakeOrca::new();
  assert_eq!(orca.check_start_gate(&repo()), StartGateVerdict::Allowed);
  orca.set_gate(repo(), StartGateVerdict::Denied(GateDenial::Cooldown));
  assert_eq!(orca.check_start_gate(&repo()), StartGateVerdict::Denied(GateDenial::Cooldown));
  orca.fail_next_record(unavailable());
  assert!(orca.record_start(&repo()).is_err());
  assert!(orca.record_start(&repo()).is_ok());

  let dispatch = orca.start_worker(&launch("spawn:a")).expect("start");
  assert_eq!(orca.worker_status(&dispatch), Ok(OrcaStatusSample::Known(OrcaWorkerStatus::Working)));
  orca.set_status(dispatch.clone(), OrcaStatusSample::Unknown);
  assert_eq!(orca.worker_status(&dispatch), Ok(OrcaStatusSample::Unknown));
  let stranger = DispatchId::parse("ctx_unknown").expect("id");
  assert_eq!(orca.worker_status(&stranger).map_err(|e| e.kind()), Err(PortErrorKind::Rejected));
  assert_eq!(orca.stop_worker(&stranger).map_err(|e| e.kind()), Err(PortErrorKind::Rejected));
  assert!(orca.stop_worker(&dispatch).is_ok());
  assert!(orca.stop_worker(&dispatch).is_ok());
  assert!(orca.is_stopped(&dispatch));
}

#[test]
fn orca_takeover_of_an_existing_worktree_is_keyed_by_idempotency_key_not_path() {
  let mut orca = FakeOrca::new();
  let takeover = |key_text: &str, raw_epoch: u64| WorkerLaunch {
    epoch: epoch(raw_epoch),
    issues: Vec::new(),
    pr: None,
    worktree: WorktreeAssignment::Existing(path("/work/repo/child-1")),
    ..launch(key_text)
  };
  let stale = orca.start_worker(&takeover("spawn:a:1", 1)).expect("stale owner");
  let fresh = orca.start_worker(&takeover("spawn:a:2", 2)).expect("new owner");
  assert_ne!(stale, fresh, "a new epoch on the same worktree must not reuse the stale dispatch");
  assert_eq!(orca.distinct_starts(), 2);
  assert_eq!(orca.start_worker(&takeover("spawn:a:2", 2)), Ok(fresh));
}

#[test]
fn orca_status_and_stop_failures_are_scripted_per_method() {
  let mut orca = FakeOrca::new();
  let dispatch = orca.start_worker(&launch("spawn:a")).expect("start");
  orca.fail_next_stop(unavailable());
  assert_eq!(orca.worker_status(&dispatch), Ok(OrcaStatusSample::Known(OrcaWorkerStatus::Working)));
  orca.fail_next_status(PortError::new(PortErrorKind::RateLimited, "scripted"));
  assert_eq!(orca.worker_status(&dispatch).map_err(|e| e.kind()), Err(PortErrorKind::RateLimited));
  assert_eq!(orca.worker_status(&dispatch), Ok(OrcaStatusSample::Known(OrcaWorkerStatus::Working)));
  assert_eq!(orca.stop_worker(&dispatch).map_err(|e| e.kind()), Err(PortErrorKind::Unavailable));
  assert!(!orca.is_stopped(&dispatch));
  assert!(orca.stop_worker(&dispatch).is_ok());
  assert!(orca.is_stopped(&dispatch));
}

#[test]
fn git_failures_are_scripted_per_method() {
  let mut git = FakeGitWorktree::new(path("/work"));
  let target = path("/work/old");
  let inspection = WorktreeInspection {
    state: WorktreeState::NoPrClean,
    unpushed_safe: true,
    inspected_at: TimestampSecs::new(9),
    pushed_branch: None,
  };
  git.set_inspection(target.clone(), inspection.clone());
  let task = TaskUlid::parse(ULID).expect("ulid");

  git.fail_next_prepare(unavailable());
  assert_eq!(git.inspect_worktree(&target), Ok(inspection.clone()));
  assert!(git.install_push_guard(&target, &task, epoch(1)).is_ok());
  assert!(git.prepare_child_worktree(&plan(1)).is_err());
  assert_eq!(git.prepared_count(), 0);
  assert!(git.prepare_child_worktree(&plan(1)).is_ok());

  git.fail_next_guard(unavailable());
  assert!(git.prepare_child_worktree(&plan(2)).is_ok());
  assert!(git.install_push_guard(&target, &task, epoch(2)).is_err());
  assert_eq!(git.guards().len(), 1);
  assert!(git.install_push_guard(&target, &task, epoch(2)).is_ok());

  git.fail_next_inspect(unavailable());
  assert!(git.install_push_guard(&target, &task, epoch(3)).is_ok());
  assert!(git.inspect_worktree(&target).is_err());
  assert_eq!(git.inspect_worktree(&target), Ok(inspection));
}

#[test]
fn host_failures_are_scripted_per_method() {
  let mut host = FakeHostBudget::new(sample());
  let worktree = path("/work/a");
  host.fail_next_activity(unavailable());
  assert_eq!(host.sample_budget(), Ok(sample()));
  assert!(host.probe_activity(&worktree).is_err());
  assert_eq!(host.probe_activity(&worktree), Ok(WorktreeActivity::default()));
  host.fail_next_budget(unavailable());
  assert_eq!(host.probe_activity(&worktree), Ok(WorktreeActivity::default()));
  assert!(host.sample_budget().is_err());
  assert_eq!(host.sample_budget(), Ok(sample()));
}

#[test]
fn git_prepare_returns_the_same_path_for_the_same_plan() {
  let mut git = FakeGitWorktree::new(path("/work/children"));
  let first = git.prepare_child_worktree(&plan(1)).expect("prepare");
  let again = git.prepare_child_worktree(&plan(1)).expect("again");
  let other = git.prepare_child_worktree(&plan(2)).expect("other");
  assert_eq!(first, again);
  assert_eq!(first.as_path(), Path::new("/work/children/child-1"));
  assert_eq!(other.as_path(), Path::new("/work/children/child-2"));
  assert_eq!(git.prepared_count(), 2);
}

#[test]
fn git_inspection_is_scripted_and_unscripted_paths_fail_safe() {
  let mut git = FakeGitWorktree::new(path("/work"));
  let target = path("/work/old");
  assert_eq!(git.inspect_worktree(&target).map_err(|e| e.kind()), Err(PortErrorKind::Rejected));
  let inspection = WorktreeInspection {
    state: WorktreeState::NoPrClean,
    unpushed_safe: true,
    inspected_at: TimestampSecs::new(9),
    pushed_branch: None,
  };
  git.set_inspection(target.clone(), inspection.clone());
  git.fail_next_inspect(unavailable());
  assert!(git.inspect_worktree(&target).is_err());
  assert_eq!(git.inspect_worktree(&target), Ok(inspection));
  let task = TaskUlid::parse(ULID).expect("ulid");
  git.install_push_guard(&target, &task, epoch(3)).expect("guard");
  assert_eq!(git.guards(), &[(target.clone(), task.clone(), epoch(3))]);
  assert_eq!(git.calls().last(), Some(&GitCall::InstallGuard { worktree: target, task, epoch: epoch(3) }));
}

#[test]
fn notifier_counts_distinct_keys_and_skips_failed_attempts() {
  let mut notifier = FakeNotifier::new();
  notifier.fail_next(unavailable());
  assert!(notifier.deliver(&message("notify:1")).is_err());
  notifier.deliver(&message("notify:1")).expect("deliver");
  notifier.deliver(&message("notify:1")).expect("redeliver");
  notifier.deliver(&message("notify:2")).expect("deliver other");
  assert_eq!(notifier.attempts(), 4);
  assert_eq!(notifier.delivered().len(), 3);
  assert_eq!(notifier.distinct_keys(), 2);
}

#[test]
fn github_answers_from_the_editable_snapshot() {
  let mut github = FakeGitHub::new();
  let issue = |n| IssueSnapshot {
    number: IssueNumber::new(n).expect("issue"),
    closed: false,
    is_bug: false,
    excluded_by_label: false,
    parent: None,
    blocked_by: Vec::new(),
    updated_at: TimestampSecs::new(1),
  };
  let pr = PrNumber::new(7).expect("pr");
  github.put_repo(RepoSnapshot {
    repo: repo(),
    fetch_started_at: TimestampSecs::new(5),
    issues: vec![issue(1), issue(2)],
    pull_requests: vec![PullRequestSnapshot {
      number: pr,
      head_ref_name: None,
      closing_issues: vec![IssueNumber::new(1).expect("issue")],
      state: ObservedGitHubState::Open,
      updated_at: TimestampSecs::new(1),
    }],
  });
  github.close_issue(&repo(), IssueNumber::new(1).expect("issue"));
  github.add_blocker(&repo(), IssueNumber::new(2).expect("issue"), IssueNumber::new(1).expect("issue"));
  github.set_pr_state(&repo(), pr, ObservedGitHubState::InMergeQueue, TimestampSecs::new(6));

  let request = TaskSnapshotRequest { repo: repo(), issues: vec![IssueNumber::new(1).expect("issue")], pr: Some(pr) };
  let task = github.fetch_task_snapshot(&request).expect("task snapshot");
  assert_eq!(task.fetch_started_at, TimestampSecs::new(5));
  assert_eq!(task.issues.len(), 1);
  assert!(task.issues.iter().all(|i| i.closed));
  assert_eq!(
    task.pull_request.map(|p| (p.state, p.updated_at)),
    Some((ObservedGitHubState::InMergeQueue, TimestampSecs::new(6)))
  );
  let snapshot = github.fetch_repo_snapshot(&repo()).expect("repo snapshot");
  assert_eq!(snapshot.issues.get(1).map(|i| i.blocked_by.clone()), Some(vec![IssueNumber::new(1).expect("issue")]));

  github.fail_next(unavailable());
  assert!(github.fetch_repo_snapshot(&repo()).is_err());
  let other = RepoId::parse("o/empty").expect("repo");
  assert!(github.fetch_repo_snapshot(&other).expect("empty").issues.is_empty());
  assert_eq!(github.calls().first(), Some(&GitHubCall::TaskSnapshot(request)));
}

#[test]
fn host_budget_and_clock_follow_the_script() {
  let mut host = FakeHostBudget::new(sample());
  let worktree = path("/work/a");
  assert_eq!(host.probe_activity(&worktree), Ok(WorktreeActivity::default()));
  let busy = WorktreeActivity { has_worktree_process: true, has_heavy_queue_job: false };
  host.set_activity(worktree.clone(), busy);
  assert_eq!(host.probe_activity(&worktree), Ok(busy));
  host.fail_next_budget(unavailable());
  assert!(host.sample_budget().is_err());
  assert_eq!(host.sample_budget(), Ok(sample()));
  assert_eq!(host.calls().first(), Some(&HostCall::Activity(worktree)));

  let mut clock = FakeClock::new(TimestampSecs::new(100));
  clock.advance_millis(1500);
  assert_eq!((clock.now_secs(), clock.now_millis()), (TimestampSecs::new(101), 101_500));
  clock.advance_secs(2);
  clock.set(TimestampSecs::new(50));
  assert_eq!(clock.now_secs(), TimestampSecs::new(50));
}

#[test]
fn port_bundle_drives_fakes_through_trait_objects_and_leaves_records_readable() {
  let mut github = FakeGitHub::new();
  let mut orca = FakeOrca::new();
  let mut git = FakeGitWorktree::new(path("/work"));
  let mut host = FakeHostBudget::new(sample());
  let mut notifier = FakeNotifier::new();
  {
    let bundle =
      PortBundle { github: &mut github, orca: &mut orca, git: &mut git, host: &mut host, notifier: &mut notifier };
    bundle.github.fetch_repo_snapshot(&repo()).expect("snapshot");
    bundle.orca.start_worker(&launch("spawn:a")).expect("start");
    bundle.git.prepare_child_worktree(&plan(1)).expect("prepare");
    bundle.host.sample_budget().expect("budget");
    bundle.notifier.deliver(&message("notify:1")).expect("deliver");
  }
  assert_eq!(github.calls().len(), 1);
  assert_eq!(orca.distinct_starts(), 1);
  assert_eq!(git.prepared_count(), 1);
  assert_eq!(host.calls(), &[HostCall::Budget]);
  assert_eq!(notifier.distinct_keys(), 1);
}
