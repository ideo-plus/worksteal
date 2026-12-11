//! 段 3e-1 の引き継ぎ（RR37-003・REV31-004・PR #42 CR #14）の結合試験。

use worksteal_domain::{FencingEpoch, ObservedGitHubState, OrcaWorkerStatus, PrNumber, TimestampSecs};
use worksteal_runtime::{
  HeartbeatInput, IssueSnapshot, ObservationInput, OrcaCall, OrcaStatusSample, PullRequestSnapshot, RepoSnapshot,
  RuntimeInput, TimerInput, WorkerLaunch, WorktreeActivity, WorktreeAssignment, WorktreeBase,
};

use crate::support::{RepoSpec, World, issue, repo};

const ALPHA: &str = "acme/alpha";

fn sample(worker: &worksteal_runtime::WorkerId, epoch: FencingEpoch) -> RuntimeInput {
  RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch,
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  })
}

/// RR37-003：標本は採った dispatch の世代を持ち、今のリースと世代が違う標本ではリースを失効させない。
#[test]
fn rr37_003_a_sample_of_another_epoch_never_fails_the_current_lease() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  let current = world.lease_epoch(ALPHA, &task).expect("leased");
  let other = FencingEpoch::new(current.get() + 7).expect("epoch");
  let input = sample(&worker, other);
  world.drive(input);
  assert_eq!(world.lease_epoch(ALPHA, &task), Some(current), "a sample of another epoch is ignored");
  assert_eq!(world.core().view().counters().stale_samples, 1);
  let input = sample(&worker, current);
  world.drive(input);
  assert_eq!(world.lease_epoch(ALPHA, &task), None, "the current epoch's Errored sample fails the lease");
}

fn observe_pr(world: &mut World, head: Option<&str>) {
  let at = TimestampSecs::new(world.now);
  let snapshot = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: at,
    issues: vec![IssueSnapshot {
      number: issue(5),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: Vec::new(),
      updated_at: at,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: PrNumber::new(40).expect("pr"),
      closing_issues: vec![issue(5)],
      state: ObservedGitHubState::Open,
      updated_at: at,
      head_ref_name: head.map(str::to_string),
    }],
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snapshot)));
}

fn last_launch(world: &World) -> WorkerLaunch {
  world
    .orca
    .calls()
    .iter()
    .rev()
    .find_map(|call| match call {
      | OrcaCall::Start(launch) => Some((**launch).clone()),
      | _ => None,
    })
    .expect("a worker was started")
}

/// REV31-004（案 b）：PR が既にあるタスクの子作業ツリーは、観測した head ブランチ（push 済み）から作る。
/// 起動要求には担当の Issue と PR の番号が載る（PR #42 CR #14）。
#[test]
fn rev31_004_child_worktree_starts_from_the_observed_pr_head_branch() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  observe_pr(&mut world, Some("feature-x"));
  assert_eq!(world.task(ALPHA, &task).pr_number, PrNumber::new(40).ok(), "the PR is linked by observation");
  world.timer(TimerInput::ScheduleRound);
  let prepared: Vec<WorktreeBase> = world
    .git
    .calls()
    .iter()
    .filter_map(|call| match call {
      | worksteal_runtime::GitCall::PrepareChild(plan) => Some(plan.base.clone()),
      | _ => None,
    })
    .collect();
  assert_eq!(prepared, vec![WorktreeBase::PushedBranch("feature-x".to_string())]);
  let launch = last_launch(&world);
  assert_eq!(launch.issues, vec![issue(5)]);
  assert_eq!(launch.pr, PrNumber::new(40).ok());
  assert!(matches!(launch.worktree, WorktreeAssignment::Existing(_)), "Orca receives the prepared worktree");
}

/// head が分からない（フォーク・未取得）ときは既定ブランチへ倒さず、`Pr` のまま Git アダプタに判断させる。
#[test]
fn rev31_004_unknown_head_keeps_the_pr_base_instead_of_the_default_branch() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[5]);
  observe_pr(&mut world, None);
  world.timer(TimerInput::ScheduleRound);
  let bases: Vec<WorktreeBase> = world
    .git
    .calls()
    .iter()
    .filter_map(|call| match call {
      | worksteal_runtime::GitCall::PrepareChild(plan) => Some(plan.base.clone()),
      | _ => None,
    })
    .collect();
  assert_eq!(bases, vec![WorktreeBase::Pr(PrNumber::new(40).expect("pr"))]);
}
