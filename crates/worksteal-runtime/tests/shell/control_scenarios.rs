//! 制御入力・Webhook の重複・起動の手順の結合試験。

use worksteal_domain::{DomainError, ObservedGitHubState, PrNumber, TimestampSecs};
use worksteal_runtime::{
  ControlInput, ControlReply, GatewayError, GitCall, ObservationInput, OrcaCall, ReportControl, RuntimeInput,
  TimerInput, WebhookDelivery, WebhookEvent,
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
