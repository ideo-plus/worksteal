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
  let pending_ids: Vec<String> = world
    .raw()
    .prepare("SELECT delivery_id FROM webhook_refetch ORDER BY delivery_id")
    .unwrap()
    .query_map([], |row| row.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect();
  if receive_new {
    assert_eq!(
      pending_ids,
      vec![format!("{ALPHA}:{:016x}", 2u64), format!("{ALPHA}:{:016x}", 3u64)],
      "PRRT_kwDOWNkIuc7DeM0P: both E2 and E3 must remain pending after stale E2 response"
    );
    world.advance(5);
    let fresh = TimestampSecs::new(world.now);
    world.github.put_repo(RepoSnapshot {
      repo: repo(ALPHA),
      fetch_started_at: fresh,
      pull_requests: vec![],
      issues: vec![
        IssueSnapshot {
          number: issue(7),
          closed: false,
          is_bug: false,
          excluded_by_label: false,
          parent: None,
          blocked_by: vec![],
          updated_at: fresh,
        },
        IssueSnapshot {
          number: issue(8),
          closed: true,
          is_bug: false,
          excluded_by_label: false,
          parent: None,
          blocked_by: vec![],
          updated_at: fresh,
        },
      ],
    });
    let before = task_fetches(&world).len();
    world.boot();
    world.timer(TimerInput::OutboxDue);
    let (closed_8, updated_8): (i64, i64) = world
      .raw()
      .query_row("SELECT closed, updated_at FROM issue_observations WHERE repo=?1 AND number=8", [ALPHA], |r| {
        Ok((r.get(0)?, r.get(1)?))
      })
      .unwrap();
    assert_eq!(
      (closed_8, updated_8),
      (1, i64::try_from(fresh.get()).unwrap()),
      "PRRT_kwDOWNkIuc7DeM0M: E3 fresh observation for #8 must be persisted after restart"
    );
    return task_fetches(&world)[before..]
      .iter()
      .filter(|r| r.repo == repo(ALPHA) && r.issues.contains(&issue(8)))
      .count();
  }
  assert!(pending_ids.is_empty(), "PRRT_kwDOWNkIuc7DeM0P: E2 must be removed when no E3 arrived");
  let before = task_fetches(&world).len();
  world.boot();
  world.timer(TimerInput::OutboxDue);
  task_fetches(&world)[before..].iter().filter(|r| r.repo == repo(ALPHA) && r.issues.contains(&issue(7))).count()
}

#[test]
fn cr_major1_issue_only_refetch_expands_all_task_issues_for_label_unexclude() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[7, 8]);
  let t0 = TimestampSecs::new(world.now);
  let snap = |at, excluded_7| RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: at,
    pull_requests: vec![],
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: false,
        is_bug: false,
        excluded_by_label: excluded_7,
        parent: None,
        blocked_by: vec![],
        updated_at: at,
      },
      IssueSnapshot {
        number: issue(8),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: at,
      },
    ],
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snap(t0, true))));
  assert!(world.task(ALPHA, &task).excluded_by_label, "setup: task must be excluded by label");

  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(snap(t1, false));
  deliver(&mut world, 101, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7)] });

  assert!(
    !world.task(ALPHA, &task).excluded_by_label,
    "PRRT_kwDOWNkIuc7DZZsA: issue-only refetch must expand owned task issues [7, 8] to clear label exclusion"
  );
}

#[test]
fn cr_major2_dropped_pr_group_keeps_applicable_fresh_issue() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[7, 8]);
  let t0 = TimestampSecs::new(world.now);
  // Seed #8 with a newer saved observation (updated_at = t0 + 100) and link PR #42.
  let seed_t = TimestampSecs::new(t0.get() + 100);
  let seed = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: seed_t,
    pull_requests: vec![PullRequestSnapshot {
      number: pr(42),
      closing_issues: vec![issue(7), issue(8)],
      state: ObservedGitHubState::Open,
      updated_at: seed_t,
      head_ref_name: None,
    }],
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t0,
      },
      IssueSnapshot {
        number: issue(8),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: seed_t,
      },
    ],
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(seed)));
  assert_eq!(world.task(ALPHA, &task).pr_number, Some(pr(42)));

  // Now refetch PR #42 + [7, 8]: #7 is fresh (closed=true, updated_at = t0 + 200),
  // #8 is stale (updated_at = t0 + 50 < seed_t).
  world.advance(200);
  let t2 = TimestampSecs::new(world.now);
  let stale_8 = TimestampSecs::new(t0.get() + 50);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t2,
    pull_requests: vec![PullRequestSnapshot {
      number: pr(42),
      closing_issues: vec![issue(7), issue(8)],
      state: ObservedGitHubState::Open,
      updated_at: t2,
      head_ref_name: None,
    }],
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t2,
      },
      IssueSnapshot {
        number: issue(8),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: stale_8,
      },
    ],
  });
  deliver(
    &mut world,
    201,
    WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(42)), issues: vec![issue(7), issue(8)] },
  );

  let (closed_7, updated_7): (i64, i64) = world
    .raw()
    .query_row("SELECT closed, updated_at FROM issue_observations WHERE repo=?1 AND number=7", [ALPHA], |r| {
      Ok((r.get(0)?, r.get(1)?))
    })
    .unwrap();
  assert_eq!(
    (closed_7, updated_7),
    (1, i64::try_from(t2.get()).unwrap()),
    "PRRT_kwDOWNkIuc7DZZsH: fresh issue #7 must be persisted even when PR group is dropped due to stale #8"
  );
  let pending: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending, 1, "delivery must remain pending because PR group / #8 was not satisfied");
  let updated_8: i64 = world
    .raw()
    .query_row("SELECT updated_at FROM issue_observations WHERE repo=?1 AND number=8", [ALPHA], |r| r.get(0))
    .unwrap();
  assert_eq!(
    updated_8,
    i64::try_from(seed_t.get()).unwrap(),
    "PRRT_kwDOWNkIuc7DeM0S: stale #8 must not regress saved updated_at"
  );
}

#[test]
fn cr_major3_pending_newer_delivery_does_not_block_current_generation_issue_observation() {
  use worksteal_runtime::{PortRequest, RuntimeEnvelope};
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let _t7 = world.enqueue(ALPHA, &[7]);
  let _t8 = world.enqueue(ALPHA, &[8]);

  // E2 arrives for #7; initial fetch fails.
  world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "transient e2"));
  deliver(&mut world, 302, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7)] });

  // E3 arrives for PR #42 + [7, 8]; E3 updates E2's generation, and E3's fetch fails (#8 deleted).
  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.fail_next(PortError::new(PortErrorKind::Malformed, "issue 8 deleted"));
  deliver(
    &mut world,
    303,
    WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(42)), issues: vec![issue(7), issue(8)] },
  );

  // Advance past retry deadline; re-issue E2 at current generation and return fresh #7 (closed=true).
  world.advance(10);
  let t2 = TimestampSecs::new(world.now);
  let fresh_7 = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t2,
    pull_requests: vec![],
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: true,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: t2,
    }],
  };
  let retry_out =
    world.core.as_mut().unwrap().handle(RuntimeEnvelope { now: t2, input: RuntimeInput::Timer(TimerInput::OutboxDue) });
  assert!(retry_out.fatal.is_none());
  let e2_order = retry_out
    .requests
    .into_iter()
    .find_map(|req| match req {
      | PortRequest::Refetch(order) if order.delivery.hash == 302 => Some(order),
      | _ => None,
    })
    .expect("E2 must be re-issued on OutboxDue");
  assert!(e2_order.generation >= 2 && e2_order.required_at >= t1);

  let applied = world.core.as_mut().unwrap().handle(RuntimeEnvelope {
    now: t2,
    input: RuntimeInput::Observation(ObservationInput::Refetched {
      delivery: e2_order.delivery,
      generation: e2_order.generation,
      received_seq: e2_order.received_seq,
      result: Ok(fresh_7),
      closed_unmerged_pr: None,
    }),
  });
  assert!(applied.fatal.is_none());

  let saved: Option<(i64, i64)> = world
    .raw()
    .query_row("SELECT closed, updated_at FROM issue_observations WHERE repo=?1 AND number=7", [ALPHA], |r| {
      Ok((r.get(0)?, r.get(1)?))
    })
    .ok();
  assert_eq!(
    saved,
    Some((1, i64::try_from(t2.get()).unwrap())),
    "PRRT_kwDOWNkIuc7DZZsN: current-generation E2 response must persist fresh #7 even while E3 is pending"
  );
  // E3 must still be pending!
  let e3_pending: i64 = world
    .raw()
    .query_row("SELECT count(*) FROM webhook_refetch WHERE delivery_id=?1", [format!("{ALPHA}:{:016x}", 303u64)], |r| {
      r.get(0)
    })
    .unwrap();
  assert_eq!(e3_pending, 1, "E3 must remain pending after E2 completes #7");
}

#[test]
fn cr_minor1_unlinked_open_pr_completes_only_its_own_delivery() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let t0 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t0,
    issues: vec![],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(42),
      closing_issues: vec![],
      state: ObservedGitHubState::Open,
      updated_at: t0,
      head_ref_name: None,
    }],
  });
  deliver(&mut world, 401, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(42)), issues: vec![] });
  let pending: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending, 0, "PRRT_kwDOWNkIuc7DZZsE: unlinked open PR delivery must complete on valid response");
  let fetches_before = task_fetches(&world).len();
  world.boot();
  world.timer(TimerInput::OutboxDue);
  assert_eq!(task_fetches(&world).len(), fetches_before, "completed unlinked PR must not refetch after restart");
}

#[test]
fn cr_minor2_all_reassigned_delivery_stops_retrying_while_keeping_history() {
  use worksteal_runtime::TaskControl;
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let t0 = TimestampSecs::new(world.now);
  let task_t = world.enqueue(ALPHA, &[7]);
  // Delivery for #7 fails initially while owned by task T.
  world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "transient"));
  deliver(&mut world, 501, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7)] });

  // Complete task T and enqueue task U owning #7 (transfers #7 from T to U).
  world.timer(TimerInput::ScheduleRound);
  let epoch = world.lease_epoch(ALPHA, &task_t).unwrap().get();
  world.control(ControlInput::Report(ReportControl::ReportComplete {
    repo: repo(ALPHA),
    task: task_t,
    epoch,
    closed_issues: vec![issue(7)],
  }));
  let _task_u = world.control(ControlInput::Task(TaskControl::Enqueue {
    repo: repo(ALPHA),
    linked_issues: vec![issue(7)],
    parent_issue: None,
    blocked_by_issues: vec![],
    priority: worksteal_domain::PriorityTier::Normal,
  }));

  let before = task_fetches(&world).len();
  world.advance(20);
  world.boot();
  world.timer(TimerInput::OutboxDue);
  assert_eq!(
    task_fetches(&world).len(),
    before,
    "PRRT_kwDOWNkIuc7DZZsJ: delivery whose targets are all reassigned must not keep retrying"
  );
  // Transfer history & dedup mark must remain preserved in SQLite.
  let (refetch_count, dedup_count): (i64, i64) = world
    .raw()
    .query_row(
      "SELECT (SELECT count(*) FROM webhook_refetch WHERE delivery_id=?1), (SELECT count(*) FROM webhook_dedup WHERE delivery_id=?1)",
      [format!("{ALPHA}:{:016x}", 501u64)],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap();
  assert_eq!((refetch_count, dedup_count), (1, 1), "transfer history and dedup mark must be preserved");
  let _ = t0;
}

#[test]
fn cr_minor3_closed_unmerged_pr_completes_while_missing_pr_stays_pending() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let t0 = TimestampSecs::new(world.now);
  // Case A: PR #42 is missing from response (no snapshot, no closed_unmerged_pr) -> stays pending.
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t0,
    issues: vec![],
    pull_requests: vec![],
  });
  deliver(&mut world, 601, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(42)), issues: vec![] });
  let pending_missing: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending_missing, 1, "missing PR response must keep delivery pending");

  // Case B: PR #42 is confirmed closed without merge -> completes!
  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![],
    pull_requests: vec![],
  });
  world.github.close_pr_unmerged(&repo(ALPHA), pr(42), t1);
  world.timer(TimerInput::OutboxDue);
  let pending_closed: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(
    pending_closed, 0,
    "PRRT_kwDOWNkIuc7DZZsK: confirmed closed-unmerged PR with valid freshness must complete the delivery"
  );
}

#[test]
fn cr_r1_major1_ignored_pr_group_does_not_drop_issue_and_label_exclusion() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[1]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 10);
  world.advance(5);
  let t1 = TimestampSecs::new(world.now);
  // PR #9 precedes #10 and also references #1; #9 is ignored by domain because task owns #10.
  let poll = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![IssueSnapshot {
      number: issue(1),
      closed: false,
      is_bug: false,
      excluded_by_label: true,
      parent: None,
      blocked_by: vec![],
      updated_at: t1,
    }],
    pull_requests: vec![
      PullRequestSnapshot {
        number: pr(9),
        closing_issues: vec![issue(1)],
        state: ObservedGitHubState::Open,
        updated_at: t1,
        head_ref_name: None,
      },
      PullRequestSnapshot {
        number: pr(10),
        closing_issues: vec![issue(1)],
        state: ObservedGitHubState::Open,
        updated_at: t1,
        head_ref_name: None,
      },
    ],
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(poll)));
  assert!(
    world.task(ALPHA, &task).excluded_by_label,
    "PRRT_kwDOWNkIuc7DeMzt: ignored PR #9 must not drop #1 exclude label for PR #10 / issue group"
  );
  let saved_at: i64 = world
    .raw()
    .query_row("SELECT updated_at FROM issue_observations WHERE repo=?1 AND number=1", [ALPHA], |r| r.get(0))
    .unwrap();
  assert_eq!(saved_at, i64::try_from(t1.get()).unwrap());
}

#[test]
fn cr_r1_major2_retry_fetches_caps_batch_per_tick_and_preserves_rest() {
  use worksteal_runtime::RuntimeEnvelope;
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world
    .raw()
    .execute_batch(
      "BEGIN;
       WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<25)
         INSERT INTO webhook_dedup SELECT printf('acme/alpha:%016x',i),1,'fixture' FROM n;
       INSERT INTO webhook_refetch
         SELECT delivery_id,rowid,rowid,1,'acme/alpha',NULL,NULL,'[7]','[]',NULL,'[[1,0]]','[null]','[]' FROM webhook_dedup;
       COMMIT;",
    )
    .unwrap();
  world.boot();
  let out = world
    .core
    .as_mut()
    .unwrap()
    .handle(RuntimeEnvelope { now: TimestampSecs::new(world.now), input: RuntimeInput::Timer(TimerInput::OutboxDue) });
  assert!(out.fatal.is_none());
  assert_eq!(out.requests.len(), 8, "PRRT_kwDOWNkIuc7DeMzx: single tick must cap refetches to 8");
  let remaining: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(remaining, 25, "unexecuted obligations must remain persisted in SQLite");
}

#[test]
fn cr_r1_minor3_issue_only_partial_progress_persists_covered_issues() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let t0 = TimestampSecs::new(world.now);
  // Seed #8 with a newer timestamp so first refetch keeps #7 and drops stale #8.
  let seed_8 = TimestampSecs::new(t0.get() + 50);
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: seed_8,
    pull_requests: vec![],
    issues: vec![IssueSnapshot {
      number: issue(8),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: seed_8,
    }],
  })));
  world.advance(100);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    pull_requests: vec![],
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
      IssueSnapshot {
        number: issue(8),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t0,
      },
    ],
  });
  deliver(&mut world, 701, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7), issue(8)] });
  let covered: String = world
    .raw()
    .query_row(
      "SELECT covered_issues FROM webhook_refetch WHERE delivery_id=?1",
      [format!("{ALPHA}:{:016x}", 701u64)],
      |r| r.get(0),
    )
    .unwrap();
  assert_eq!(covered, "[7]", "PRRT_kwDOWNkIuc7DeMzz: issue-only partial progress must persist covered_issues");
}

#[test]
fn cr_r1_major4_in_merge_queue_pr_refetch_completes_without_retransition() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[7]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 42);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    801,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  assert_eq!(world.state(ALPHA, &task), TaskState::InMergeQueue);

  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: t1,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(42),
      closing_issues: vec![issue(7)],
      state: ObservedGitHubState::InMergeQueue,
      updated_at: t1,
      head_ref_name: None,
    }],
  });
  deliver(&mut world, 802, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(pr(42)), issues: vec![issue(7)] });
  let pending: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending, 0, "PRRT_kwDOWNkIuc7DeMz3: fresh InMergeQueue PR refetch must complete the delivery");
  assert_eq!(world.state(ALPHA, &task), TaskState::InMergeQueue);
  let saved_7: i64 = world
    .raw()
    .query_row("SELECT updated_at FROM issue_observations WHERE repo=?1 AND number=7", [ALPHA], |r| r.get(0))
    .unwrap();
  assert_eq!(saved_7, i64::try_from(t1.get()).unwrap());
}

#[test]
fn cr_r1_minor5_awaiting_issue_close_unverified_closure_still_saves_open_issue_and_label() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[7, 8]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 42);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    901,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  // Fail the post-merge refetch so #8 has no saved observation.
  world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "offline"));
  deliver(
    &mut world,
    902,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::Merged, at: t0 },
  );
  assert_eq!(world.state(ALPHA, &task), TaskState::AwaitingIssueClose);

  // Repo poll returns only OPEN #7 with exclude label (#8 is closed and absent from OPEN-only poll).
  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    pull_requests: vec![],
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: false,
      is_bug: false,
      excluded_by_label: true,
      parent: None,
      blocked_by: vec![],
      updated_at: t1,
    }],
  })));
  assert!(
    world.task(ALPHA, &task).excluded_by_label,
    "PRRT_kwDOWNkIuc7DeMz6: OPEN #7 label sync must not be blocked when #8 closure evidence is missing"
  );
  let saved_7: i64 = world
    .raw()
    .query_row("SELECT updated_at FROM issue_observations WHERE repo=?1 AND number=7", [ALPHA], |r| r.get(0))
    .unwrap();
  assert_eq!(saved_7, i64::try_from(t1.get()).unwrap());
}

#[test]
fn cr_r1_arch1_issue_only_refetch_recovers_missed_merge_of_linked_pr() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[7]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task, 42);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    951,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  assert_eq!(world.state(ALPHA, &task), TaskState::InMergeQueue);

  // Merge webhook is missed; a subsequent issue-only Reconcile arrives for #7 while PR #42 is Merged on GitHub.
  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: true,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: t1,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(42),
      closing_issues: vec![issue(7)],
      state: ObservedGitHubState::Merged,
      updated_at: t1,
      head_ref_name: None,
    }],
  });
  deliver(&mut world, 952, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7)] });
  assert_eq!(
    world.state(ALPHA, &task),
    TaskState::Completed,
    "Architecture #1: issue-only refetch must also recover missed merge of the task's linked PR"
  );
}

#[test]
fn cr_r2_major1_multi_task_issue_only_refetch_recovers_all_linked_pr_merges() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  let task_a = world.enqueue(ALPHA, &[7]);
  let task_b = world.enqueue(ALPHA, &[8]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task_a, 42);
  link_pr(&mut world, &task_b, 43);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    961,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  deliver(
    &mut world,
    962,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(43), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  assert_eq!(world.state(ALPHA, &task_a), TaskState::InMergeQueue);
  assert_eq!(world.state(ALPHA, &task_b), TaskState::InMergeQueue);

  // Both merge webhooks are missed; a single multi-issue Reconcile arrives for [7, 8].
  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
      IssueSnapshot {
        number: issue(8),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
    ],
    pull_requests: vec![
      PullRequestSnapshot {
        number: pr(42),
        closing_issues: vec![issue(7)],
        state: ObservedGitHubState::Merged,
        updated_at: t1,
        head_ref_name: None,
      },
      PullRequestSnapshot {
        number: pr(43),
        closing_issues: vec![issue(8)],
        state: ObservedGitHubState::Merged,
        updated_at: t1,
        head_ref_name: None,
      },
    ],
  });
  deliver(&mut world, 963, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7), issue(8)] });
  assert_eq!(
    world.state(ALPHA, &task_a),
    TaskState::Completed,
    "PRRT_kwDOWNkIuc7DeaS0: first task PR #42 merge must be recovered"
  );
  assert_eq!(
    world.state(ALPHA, &task_b),
    TaskState::Completed,
    "PRRT_kwDOWNkIuc7DeaS0: second task PR #43 merge must also be recovered"
  );
  let pending: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending, 0, "issue-only delivery must complete");
}

#[test]
fn cr_r2_major1_multi_task_pr_fetch_failure_isolates_other_task_and_issues() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  let task_a = world.enqueue(ALPHA, &[7]);
  let task_b = world.enqueue(ALPHA, &[8]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task_a, 42);
  link_pr(&mut world, &task_b, 43);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    971,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  deliver(
    &mut world,
    972,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(43), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );

  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  // PR #43 is unavailable on GitHub while PR #42 is Merged and both issues [7, 8] are closed.
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
      IssueSnapshot {
        number: issue(8),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
    ],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(42),
      closing_issues: vec![issue(7)],
      state: ObservedGitHubState::Merged,
      updated_at: t1,
      head_ref_name: None,
    }],
  });
  deliver(&mut world, 973, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7), issue(8)] });
  assert_eq!(world.state(ALPHA, &task_a), TaskState::Completed, "task A PR #42 must still complete");
  assert_eq!(world.state(ALPHA, &task_b), TaskState::InMergeQueue, "task B stays InMergeQueue until PR #43 is seen");
  let saved_8: i64 = world
    .raw()
    .query_row("SELECT updated_at FROM issue_observations WHERE repo=?1 AND number=8", [ALPHA], |r| r.get(0))
    .unwrap();
  assert_eq!(saved_8, i64::try_from(t1.get()).unwrap(), "issue #8 observation must still be persisted");
  // PR #43 obligation must remain persisted in SQLite and recover after restart.
  let remaining_prs: Vec<i64> = world
    .raw()
    .prepare("SELECT pr FROM webhook_refetch ORDER BY pr")
    .unwrap()
    .query_map([], |r| r.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect();
  assert_eq!(remaining_prs, vec![43], "PRRT_kwDOWNkIuc7DepPi: failed PR #43 must keep its persistent obligation");

  world.boot();
  world.advance(10);
  let t2 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t2,
    issues: vec![IssueSnapshot {
      number: issue(8),
      closed: true,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: t2,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(43),
      closing_issues: vec![issue(8)],
      state: ObservedGitHubState::Merged,
      updated_at: t2,
      head_ref_name: None,
    }],
  });
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.state(ALPHA, &task_b), TaskState::Completed, "PR #43 must recover after restart");
  let pending: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending, 0, "PR #43 obligation must complete in the same transaction as its merge");
}

#[test]
fn cr_r3_major1_multi_pr_obligations_survive_crash_after_issue_completion() {
  use worksteal_runtime::{PortBundle, PortRequest, RuntimeEnvelope, SyncDriver};
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  let task_a = world.enqueue(ALPHA, &[7]);
  let task_b = world.enqueue(ALPHA, &[8]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task_a, 42);
  link_pr(&mut world, &task_b, 43);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    981,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  deliver(
    &mut world,
    982,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(43), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );

  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
      IssueSnapshot {
        number: issue(8),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
    ],
    pull_requests: vec![
      PullRequestSnapshot {
        number: pr(42),
        closing_issues: vec![issue(7)],
        state: ObservedGitHubState::Merged,
        updated_at: t1,
        head_ref_name: None,
      },
      PullRequestSnapshot {
        number: pr(43),
        closing_issues: vec![issue(8)],
        state: ObservedGitHubState::Merged,
        updated_at: t1,
        head_ref_name: None,
      },
    ],
  });
  let out = world.core.as_mut().unwrap().handle(RuntimeEnvelope {
    now: t1,
    input: RuntimeInput::Observation(ObservationInput::WebhookReceived(WebhookDelivery {
      delivery_id_hash: 983,
      received_at: t1,
      event: WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7), issue(8)] },
    })),
  });
  assert!(out.fatal.is_none());
  // Execute ONLY the Issue-only Refetch (pr: None), then crash before PR #42 and PR #43 run.
  let issue_req = out
    .requests
    .into_iter()
    .find(|req| matches!(req, PortRequest::Refetch(o) if o.request.pr.is_none()))
    .expect("issue-only refetch request");
  let driver = SyncDriver::new(world.config_path(), crate::support::env());
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut world.orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let issue_res = driver.execute(&mut ports, issue_req);
  let applied = world.core.as_mut().unwrap().handle(RuntimeEnvelope { now: t1, input: issue_res });
  assert!(applied.fatal.is_none());

  // Crash right after Issue-only completion; both PR #42 and PR #43 obligations must remain persisted.
  let persisted_prs: Vec<i64> = world
    .raw()
    .prepare("SELECT pr FROM webhook_refetch ORDER BY pr")
    .unwrap()
    .query_map([], |r| r.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect();
  assert_eq!(persisted_prs, vec![42, 43], "PRRT_kwDOWNkIuc7DepPi: both PR obligations must survive issue completion");

  world.boot();
  world.timer(TimerInput::OutboxDue);
  assert_eq!(world.state(ALPHA, &task_a), TaskState::Completed);
  assert_eq!(world.state(ALPHA, &task_b), TaskState::Completed);
  let pending: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending, 0);
}

#[test]
fn cr_r4_major1_parent_redelivery_after_ttl_reuses_pending_child_without_corruption() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  let task_a = world.enqueue(ALPHA, &[7]);
  let task_b = world.enqueue(ALPHA, &[8]);
  world.timer(TimerInput::ScheduleRound);
  link_pr(&mut world, &task_a, 42);
  link_pr(&mut world, &task_b, 43);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    991,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  deliver(
    &mut world,
    992,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(43), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );

  // Parent Issue-only completes while both PR #42 and PR #43 are missing so their child obligations stay pending.
  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
      IssueSnapshot {
        number: issue(8),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
    ],
    pull_requests: vec![],
  });
  deliver(&mut world, 993, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7), issue(8)] });
  let query_pr43_rows = |world: &World| -> Vec<(String, String, i64)> {
    world
      .raw()
      .prepare(
        "SELECT delivery_id, issues, received_seq FROM webhook_refetch WHERE repo=?1 AND pr=43 ORDER BY delivery_id",
      )
      .unwrap()
      .query_map([ALPHA], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
      .unwrap()
      .map(Result::unwrap)
      .collect()
  };
  let child_before = query_pr43_rows(&world);
  assert_eq!(child_before.len(), 1, "PRRT_kwDOWNkIuc7DfBNe: must have exactly one PR #43 child row before redelivery");
  assert_eq!(child_before[0].1, "[8]");

  // Add unowned issue #9 to PR #43's task so task_b.linked_issues becomes [8, 9].
  world.advance(5);
  let t2 = TimestampSecs::new(world.now);
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t2,
    issues: vec![IssueSnapshot {
      number: issue(9),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: t2,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: pr(43),
      closing_issues: vec![issue(8), issue(9)],
      state: ObservedGitHubState::Open,
      updated_at: t2,
      head_ref_name: None,
    }],
  })));
  assert_eq!(world.task(ALPHA, &task_b).linked_issues, vec![issue(8), issue(9)]);

  // Prune parent dedup after actual configured TTL while keeping pending child obligations.
  let ttl = world.core().view().config().storage().webhook_dedup_ttl_sec.get();
  world.advance(ttl + 1);
  let maint_report = world.drive(RuntimeInput::Timer(TimerInput::Maintenance));
  assert!(maint_report.fatal.is_none(), "PRRT_kwDOWNkIuc7DfBNa: Maintenance must succeed");
  let parent_dedup_after_prune: i64 = world
    .raw()
    .query_row("SELECT count(*) FROM webhook_dedup WHERE delivery_id=?1", [format!("{ALPHA}:{:016x}", 993u64)], |r| {
      r.get(0)
    })
    .unwrap();
  assert_eq!(parent_dedup_after_prune, 0, "PRRT_kwDOWNkIuc7DfBNa: parent dedup row must be pruned after TTL");
  let t3 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t3,
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t3,
      },
      IssueSnapshot {
        number: issue(8),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t3,
      },
    ],
    pull_requests: vec![],
  });
  // Redeliver parent delivery 993 after TTL! Must be accepted and reuse existing PR #43 child without duplication/corruption.
  let accepted_before = world.core().view().counters().accepted_webhooks;
  deliver(&mut world, 993, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7), issue(8)] });
  assert_eq!(
    world.core().view().counters().accepted_webhooks,
    accepted_before + 1,
    "PRRT_kwDOWNkIuc7DfBNa: parent redelivery after TTL must be accepted (not dedup-dropped)"
  );
  let child_after = query_pr43_rows(&world);
  assert_eq!(
    child_after, child_before,
    "PRRT_kwDOWNkIuc7DfBNe: must keep exactly one PR #43 child row with identical delivery_id, issues, and received_seq"
  );
  // Restart must succeed without store_failed!
  world.boot();
}

#[test]
fn cr_r4_major2_retry_creates_persistent_multi_pr_children_linked_after_receive() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 2)], false);
  let task_a = world.enqueue(ALPHA, &[7]);
  let task_b = world.enqueue(ALPHA, &[8]);
  world.timer(TimerInput::ScheduleRound);

  // Issue-only delivery arrives BEFORE any PR is linked; initial fetch fails so parent stays pending.
  world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "transient"));
  deliver(&mut world, 995, WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7), issue(8)] });
  let initial_prs: i64 =
    world.raw().query_row("SELECT count(*) FROM webhook_refetch WHERE pr IS NOT NULL", [], |r| r.get(0)).unwrap();
  assert_eq!(initial_prs, 0);

  // Now both tasks link PR #42 and PR #43 and enter InMergeQueue, then both merge webhooks are missed.
  link_pr(&mut world, &task_a, 42);
  link_pr(&mut world, &task_b, 43);
  let t0 = TimestampSecs::new(world.now);
  deliver(
    &mut world,
    996,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(42), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );
  deliver(
    &mut world,
    997,
    WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: pr(43), state: ObservedGitHubState::InMergeQueue, at: t0 },
  );

  // Retry parent on OutboxDue: must atomically persist child obligations for PR #42 and PR #43 and recover both merges!
  world.advance(10);
  let t1 = TimestampSecs::new(world.now);
  world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: t1,
    issues: vec![
      IssueSnapshot {
        number: issue(7),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
      IssueSnapshot {
        number: issue(8),
        closed: true,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: t1,
      },
    ],
    pull_requests: vec![
      PullRequestSnapshot {
        number: pr(42),
        closing_issues: vec![issue(7)],
        state: ObservedGitHubState::Merged,
        updated_at: t1,
        head_ref_name: None,
      },
      PullRequestSnapshot {
        number: pr(43),
        closing_issues: vec![issue(8)],
        state: ObservedGitHubState::Merged,
        updated_at: t1,
        head_ref_name: None,
      },
    ],
  });
  // Handle ONLY TimerInput::OutboxDue (without executing fetches yet) and verify both PR #42 and #43 child rows are persisted in SQLite.
  let out = world
    .core
    .as_mut()
    .unwrap()
    .handle(worksteal_runtime::RuntimeEnvelope { now: t1, input: RuntimeInput::Timer(TimerInput::OutboxDue) });
  assert!(out.fatal.is_none());
  let persisted_prs: Vec<i64> = world
    .raw()
    .prepare("SELECT pr FROM webhook_refetch WHERE repo=?1 AND pr IS NOT NULL ORDER BY pr")
    .unwrap()
    .query_map([ALPHA], |r| r.get(0))
    .unwrap()
    .map(Result::unwrap)
    .collect();
  assert_eq!(
    persisted_prs,
    vec![42, 43],
    "PRRT_kwDOWNkIuc7DfBNi: retry must persist PR #42 and #43 child obligations to SQLite before fetch execution"
  );

  // Restart before executing those fetches, then let OutboxDue recover both merges from SQLite.
  world.boot();
  world.timer(TimerInput::OutboxDue);
  assert_eq!(
    world.state(ALPHA, &task_a),
    TaskState::Completed,
    "PRRT_kwDOWNkIuc7De0sT: retry must create child obligation and recover PR #42 merge"
  );
  assert_eq!(
    world.state(ALPHA, &task_b),
    TaskState::Completed,
    "PRRT_kwDOWNkIuc7De0sT: retry must create child obligation and recover PR #43 merge"
  );
  let pending: i64 = world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(pending, 0);
}
