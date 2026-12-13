//! GitHub の観測の結合試験（未知リポジトリの Webhook・取得失敗が続くタスク）。

use worksteal_domain::{ObservedGitHubState, PrNumber, TaskState, TimestampSecs};
use worksteal_runtime::{
  ControlInput, GitHubCall, IssueSnapshot, LieutenantNotice, ObservationInput, PortError, PortErrorKind,
  PullRequestSnapshot, RepoSnapshot, ReportControl, RuntimeInput, TaskUlid, TimerInput, WebhookDelivery, WebhookEvent,
};

use crate::support::{RepoSpec, World, issue, repo};

const ALPHA: &str = "acme/alpha";

fn pr(n: u64) -> PrNumber {
  PrNumber::new(n).expect("pr")
}

fn deliver(world: &mut World, id: u64, event: WebhookEvent) {
  let delivery = WebhookDelivery { delivery_id_hash: id, received_at: TimestampSecs::new(world.now), event };
  let report = world.drive(RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)));
  assert!(report.fatal.is_none(), "{:?}", report.fatal);
}

fn task_fetches(world: &World) -> Vec<worksteal_runtime::TaskSnapshotRequest> {
  world
    .github
    .calls()
    .iter()
    .filter_map(|call| match call {
      | GitHubCall::TaskSnapshot(request) => Some(request.clone()),
      | GitHubCall::RepoSnapshot(_) => None,
    })
    .collect()
}

fn malformed() -> PortError {
  PortError::new(PortErrorKind::Malformed, "graphql_not_found:issue")
}

fn link_pr(world: &mut World, task: &TaskUlid, pr_number: u64) {
  let epoch = world.lease_epoch(ALPHA, task).expect("leased").get();
  let report = ReportControl::ReportStatus { repo: repo(ALPHA), task: task.clone(), epoch, pr: Some(pr(pr_number)) };
  world.control(ControlInput::Report(report));
}

/// REV37-002：設定にないリポジトリの Webhook は GitHub を呼ばず、処理済みの記録と監査行を 1 つずつ書いて捨てる。
#[test]
fn unknown_repository_webhooks_are_dropped_and_audited() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let unknown = repo("evil/unknown");
  let events = [
    WebhookEvent::Reconcile { repo: unknown.clone(), pr: Some(pr(5)), issues: vec![issue(1)] },
    WebhookEvent::MergeQueue {
      repo: unknown.clone(),
      pr: pr(5),
      state: ObservedGitHubState::Merged,
      at: TimestampSecs::new(world.now),
    },
    WebhookEvent::MergeQueue {
      repo: unknown,
      pr: pr(6),
      state: ObservedGitHubState::Open,
      at: TimestampSecs::new(world.now),
    },
  ];
  for (id, event) in (1_u64..).zip(events) {
    deliver(&mut world, id, event);
    assert!(world.github.calls().is_empty(), "no GitHub call for an unknown repository");
    assert_eq!(world.audit_count("WebhookUnknownRepo"), i64::try_from(id).expect("id"), "one audit row per webhook");
  }
  let dedup: i64 = world.raw().query_row("SELECT count(*) FROM webhook_dedup", [], |row| row.get(0)).expect("dedup");
  assert_eq!(dedup, 3, "each delivery is still marked as processed");
}

/// `AwaitingIssueClose` のタスクを作る（PR 360 がマージ済み、Issue は閉じていない）。
fn awaiting_issue_close(world: &mut World) -> TaskUlid {
  let task = world.enqueue(ALPHA, &[261]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(world, &task, 360);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(world.now),
    issues: vec![IssueSnapshot {
      number: issue(261),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: Vec::new(),
      updated_at: TimestampSecs::new(world.now),
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(360),
      head_ref_name: None,
      closing_issues: vec![issue(261)],
      state: ObservedGitHubState::Merged,
      updated_at: TimestampSecs::new(world.now),
    }],
  });
  let at = TimestampSecs::new(world.now);
  deliver(
    world,
    1,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(360), state: ObservedGitHubState::InMergeQueue, at },
  );
  deliver(
    world,
    2,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(360), state: ObservedGitHubState::Merged, at },
  );
  assert_eq!(world.state(ALPHA, &task), TaskState::AwaitingIssueClose);
  task
}

/// REV37-013：Issue を引けない（`Malformed`）取得が続くタスクは、上限の回数で取り直しを止めて担当 Orca Bot へ 1 回知らせる。
#[test]
fn repeatedly_malformed_fetch_stops_and_notifies_once() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = awaiting_issue_close(&mut world);
  let before = task_fetches(&world).len();
  for _ in 0..8 {
    world.github.fail_next(malformed());
    world.advance(60);
    world.timer(TimerInput::IssueCloseSweep);
  }
  let fetched = task_fetches(&world).len() - before;
  assert_eq!(fetched, 3, "the sweep stops refetching after three consecutive Malformed failures");
  world.timer(TimerInput::OutboxDue);
  let notices: Vec<_> = world
    .notifier
    .delivered()
    .iter()
    .filter_map(|m| match &m.body {
      | LieutenantNotice::SnapshotUnavailable { task, failures, .. } => Some((task.clone(), *failures)),
      | _ => None,
    })
    .collect();
  assert_eq!(notices, vec![(task, 3)], "the lieutenant hears about the task exactly once");
}

/// REV37-013：PR が紐付いた（マージ前の）タスクは、上限に達したら PR だけを取り直してマージを確かめる。
#[test]
fn malformed_fetch_falls_back_to_the_pull_request_alone() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[300]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 400);
  for id in 1..=3 {
    world.github.fail_next(malformed());
    deliver(&mut world, id, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(400)), issues: vec![issue(300)] });
  }
  let fetches = task_fetches(&world);
  let last = fetches.last().expect("a fallback fetch");
  assert_eq!(fetches.len(), 4, "three failures and one fallback: {fetches:?}");
  assert!(last.issues.is_empty() && last.pr == Some(pr(400)), "the fallback asks for the PR alone: {last:?}");
}

#[test]
fn issue43_reconcile_survives_restart_after_dedup_commit() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let event = WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(43)), issues: vec![issue(7)] };
  let now = TimestampSecs::new(world.now);
  let delivery = WebhookDelivery { delivery_id_hash: 43, received_at: now, event: event.clone() };
  let input = RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery));
  let out = world.core.as_mut().unwrap().handle(worksteal_runtime::RuntimeEnvelope { now, input });
  assert!(out.fatal.is_none());
  assert!(!out.requests.is_empty());
  // 取引確定後、ドライバが取得を実行する直前に停止する。
  drop(out);
  world.boot();
  deliver(&mut world, 43, event);
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.core().view().counters().duplicate_webhooks, 1);
  let expected = worksteal_runtime::TaskSnapshotRequest { repo: repo(ALPHA), issues: vec![issue(7)], pr: Some(pr(43)) };
  assert_eq!(task_fetches(&world), [expected]);
}

#[test]
fn sc_046_issue43_old_response_leaves_new_receipt_recoverable() {
  assert_eq!(fetches_after_response_and_restart(true), 1);
}

#[test]
fn issue43_completed_receipt_stays_complete_after_restart() {
  assert_eq!(fetches_after_response_and_restart(false), 0);
}

fn fetches_after_response_and_restart(receive_new: bool) -> usize {
  use worksteal_runtime::{PortBundle, RuntimeEnvelope, SyncDriver};
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let early = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: early,
    pull_requests: vec![],
    issues: [7, 8]
      .map(|n| IssueSnapshot {
        number: issue(n),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: early,
      })
      .to_vec(),
  });
  let receipt = |id, now, issues| RuntimeEnvelope {
    now,
    input: RuntimeInput::Observation(ObservationInput::WebhookReceived(WebhookDelivery {
      delivery_id_hash: id,
      received_at: now,
      event: WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues },
    })),
  };
  let first = world.core.as_mut().unwrap().handle(receipt(2, early, vec![issue(7)]));
  let [request] = first.requests.try_into().expect("one request for E2");
  let driver = SyncDriver::new(world.config_path(), crate::support::env());
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut world.orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let response = driver.execute(&mut ports, request);
  if receive_new {
    world.advance(1);
    let pending =
      world.core.as_mut().unwrap().handle(receipt(3, TimestampSecs::new(world.now), vec![issue(7), issue(8)]));
    assert!(pending.fatal.is_none());
  }
  let applied =
    world.core.as_mut().unwrap().handle(RuntimeEnvelope { now: TimestampSecs::new(world.now), input: response });
  assert!(applied.fatal.is_none());
  let before = task_fetches(&world).len();
  world.boot();
  world.timer(TimerInput::OutboxDue);
  task_fetches(&world)[before..]
    .iter()
    .filter(|r| r.repo == repo(ALPHA) && r.issues.contains(&issue(if receive_new { 8 } else { 7 })))
    .count()
}
