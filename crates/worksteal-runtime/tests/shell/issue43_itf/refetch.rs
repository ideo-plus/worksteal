//! 受領・取得・応答・確定を分け、各順序点の永続集合と適用位置をITFに照合する。
use super::*;
use crate::support::issue;
use std::collections::BTreeMap;
use worksteal_domain::{ObservedGitHubState, PrNumber};

struct Replay {
  world: World,
  requests: BTreeMap<u64, PortRequest>,
  fetching: Option<PortRequest>,
  response: Option<RuntimeInput>,
  base: u64,
}
impl Replay {
  fn new() -> Self {
    let world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
    Self { base: world.now, world, requests: BTreeMap::new(), fetching: None, response: None }
  }
  fn keep(&mut self, requests: Vec<PortRequest>) {
    for request in requests {
      let PortRequest::Refetch(order) = &request else { panic!("unexpected request {request:?}") };
      self.requests.insert(order.delivery.hash, request);
    }
  }
  fn receive(&mut self, id: u64) {
    self.world.now = self.world.now.max(self.base + id);
    let event =
      WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(PrNumber::new(43).unwrap()), issues: vec![issue(7)] };
    let receipt = WebhookDelivery { delivery_id_hash: id, received_at: TimestampSecs::new(self.world.now), event };
    let requests = handle(&mut self.world, RuntimeInput::Observation(ObservationInput::WebhookReceived(receipt)));
    self.keep(requests);
  }
  fn restart(&mut self) {
    self.requests.clear();
    self.fetching = None;
    self.response = None;
    let requests = recover(&mut self.world);
    self.keep(requests);
  }
  fn fetch(&mut self, id: u64) {
    if !self.requests.contains_key(&id) {
      self.world.advance(5);
      let requests = handle(&mut self.world, RuntimeInput::Timer(TimerInput::OutboxDue));
      self.keep(requests);
    }
    self.fetching = self.requests.remove(&id);
    assert!(self.fetching.is_some());
  }
  fn respond(&mut self, fresh: u64, complete: bool) {
    let updated_at = TimestampSecs::new(self.base + fresh);
    self.world.github.put_repo(RepoSnapshot {
      repo: repo(ALPHA),
      fetch_started_at: TimestampSecs::new(self.world.now),
      issues: if complete {
        vec![IssueSnapshot {
          number: issue(7),
          closed: false,
          is_bug: false,
          excluded_by_label: false,
          parent: None,
          blocked_by: vec![],
          updated_at,
        }]
      } else {
        vec![]
      },
      pull_requests: vec![PullRequestSnapshot {
        number: PrNumber::new(43).unwrap(),
        closing_issues: vec![issue(7)],
        state: ObservedGitHubState::Open,
        updated_at,
        head_ref_name: None,
      }],
    });
    self.response = Some(execute(&mut self.world, self.fetching.take().unwrap()));
  }
  fn commit(&mut self) {
    let requests = handle(&mut self.world, self.response.take().unwrap());
    self.keep(requests);
  }
  fn matches(&self, state: &Value) -> bool {
    let db = self.world.raw();
    let seen: i64 = db.query_row("SELECT count(*) FROM webhook_dedup", [], |r| r.get(0)).unwrap();
    let pending: Vec<u64> = db
      .prepare("SELECT delivery_id FROM webhook_refetch ORDER BY delivery_id")
      .unwrap()
      .query_map([], |r| r.get::<_, String>(0))
      .unwrap()
      .map(|r| u64::from_str_radix(r.unwrap().rsplit_once(':').unwrap().1, 16).unwrap())
      .collect();
    let applied: Option<i64> = db.query_row("SELECT max(last_github_updated_at) FROM tasks", [], |r| r.get(0)).unwrap();
    let w = &state["w"];
    let expected: Vec<_> = w["pending"]["#set"].as_array().unwrap().iter().map(number).collect();
    let applied = applied.map_or(0, |v| u64::try_from(v).unwrap() - self.base);
    seen as u64 == number(&w["seen"]) && pending == expected && applied == number(&w["applied"])
  }
}

#[test]
fn issue43_itf_refetch_receipt_to_application() {
  let trace = states("replayTest_0.itf.json");
  let mut r = Replay::new();
  let mut states = trace.iter();
  macro_rules! step {
    ($op:expr) => {{
      $op;
      let state = states.next().unwrap();
      assert!(r.matches(state), "{}", state);
    }};
  }
  assert!(r.matches(states.next().unwrap()));
  step!(r.receive(1));
  step!(r.restart());
  step!(r.receive(1));
  step!(r.fetch(1));
  step!(r.receive(2));
  step!(r.respond(1, true));
  step!(r.commit());
  step!(r.fetch(2));
  step!(r.respond(2, true));
  step!(r.restart());
  step!(r.fetch(2));
  step!(r.respond(2, false));
  step!(r.commit());
  step!(r.fetch(2));
  step!(r.respond(2, true));
  step!(r.commit());
  step!(r.fetch(1));
  step!(r.respond(1, true));
  step!(r.commit());
  step!(r.restart());
  step!(r.receive(2));
  assert!(states.next().is_none());
}

#[test]
fn issue43_itf_refetch_mutants_diverge_at_the_violation() {
  for mutation in ["splitStep", "earlyStep", "staleStep"] {
    let trace = states(&format!("mutants/refetch_test-{mutation}.itf.json"));
    let mut r = Replay::new();
    assert!(r.matches(&trace[0]));
    r.receive(1);
    if mutation != "splitStep" {
      assert!(r.matches(&trace[1]));
      r.fetch(1);
      assert!(r.matches(&trace[2]));
      r.respond(1, true);
      if mutation == "staleStep" {
        assert!(r.matches(&trace[3]));
        r.receive(2);
        assert!(r.matches(&trace[4]));
        r.commit();
      }
    }
    assert!(!r.matches(trace.last().unwrap()), "{mutation}");
  }
}

#[test]
fn two_repositories_recover_the_same_delivery_number_after_ttl() {
  let repos = [RepoSpec::new(ALPHA, 1), RepoSpec::new("acme/beta", 1)];
  let mut w = World::start(&repos, false);
  let receipt = |name: &str, now| {
    RuntimeInput::Observation(ObservationInput::WebhookReceived(WebhookDelivery {
      delivery_id_hash: 7,
      received_at: TimestampSecs::new(now),
      event: WebhookEvent::Reconcile { repo: repo(name), pr: None, issues: vec![] },
    }))
  };
  for name in repos.map(|r| r.name) {
    w.github.fail_next(PortError::new(PortErrorKind::Unavailable, "offline"));
    assert!(w.drive(receipt(name, w.now)).fatal.is_none());
  }
  let expected = repos.map(|r| GitHubCall::RepoSnapshot(repo(r.name)));
  assert_eq!(w.github.calls(), expected);
  w.advance(w.core().view().config().storage().webhook_dedup_ttl_sec.get() + 1);
  w.timer(TimerInput::Maintenance);
  for name in repos.map(|r| r.name) {
    w.github.put_repo(RepoSnapshot {
      repo: repo(name),
      fetch_started_at: TimestampSecs::new(w.now),
      issues: vec![],
      pull_requests: vec![],
    });
  }
  w.boot();
  let count: i64 = w.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
  assert_eq!(count, 0);
  assert_eq!(&w.github.calls()[2..], expected);
  for name in repos.map(|r| r.name) {
    w.drive(receipt(name, w.now));
  }
  assert_eq!(w.github.calls().len(), 4);
}

#[test]
fn older_delivery_retried_first_cannot_certify_a_newer_receipt() {
  let mut r = Replay::new();
  r.receive(1);
  r.receive(2);
  r.restart();
  r.fetch(1);
  r.respond(2, true);
  r.commit();
  // 現在世代の E2 応答は観測を適用して E2 を完了するが、E3（delivery 2）は完了させない。
  let pending: Vec<u64> = r
    .world
    .raw()
    .prepare("SELECT delivery_id FROM webhook_refetch ORDER BY delivery_id")
    .unwrap()
    .query_map([], |row| row.get::<_, String>(0))
    .unwrap()
    .map(|row| u64::from_str_radix(row.unwrap().rsplit_once(':').unwrap().1, 16).unwrap())
    .collect();
  assert_eq!(pending, vec![2], "E2's current-generation response must not certify E3");
  r.fetch(2);
  r.respond(2, true);
  r.commit();
  let trace = states("replayTest_0.itf.json");
  assert!(r.matches(&trace[19]), "E3 completes only after its own fetch and commit");
}

#[test]
fn saved_evidence_retires_prior_delivery_on_partial_response() {
  let mut r = Replay::new();
  r.receive(1);
  r.fetch(1);
  r.receive(2);
  r.respond(1, true);
  r.commit();
  r.fetch(2);
  r.respond(2, true);
  r.commit();
  r.restart();
  r.fetch(1);
  r.respond(1, false);
  r.commit();
  let trace = states("replayTest_0.itf.json");
  assert!(r.matches(&trace[19]), "prior delivery retires using saved evidence even on a partial response");
}

#[test]
fn sqlite_failure_rolls_back_receipt_and_observation_transactions() {
  let mut r = Replay::new();
  let db = r.world.raw();
  let trigger = |sql: &str| db.execute_batch(sql).unwrap();
  trigger("CREATE TRIGGER fail_receipt BEFORE INSERT ON webhook_refetch BEGIN SELECT RAISE(ABORT,'fixture'); END;");
  let delivery = WebhookDelivery {
    delivery_id_hash: 1,
    received_at: TimestampSecs::new(r.world.now),
    event: WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(PrNumber::new(43).unwrap()), issues: vec![issue(7)] },
  };
  let receive = RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery));
  let at = TimestampSecs::new(r.world.now);
  let failed = r.world.core.as_mut().unwrap().handle(RuntimeEnvelope { now: at, input: receive });
  assert!(failed.fatal.is_some() && failed.requests.is_empty());
  let normal = states("replayTest_0.itf.json");
  assert!(r.matches(&normal[0]));
  trigger("DROP TRIGGER fail_receipt");
  r.restart();
  r.receive(1);
  r.fetch(1);
  r.respond(1, true);
  trigger("CREATE TRIGGER fail_completion BEFORE DELETE ON webhook_refetch BEGIN SELECT RAISE(ABORT,'fixture'); END;");
  let result = r.response.take().unwrap();
  let failed =
    r.world.core.as_mut().unwrap().handle(RuntimeEnvelope { now: TimestampSecs::new(r.world.now), input: result });
  assert!(failed.fatal.is_some() && failed.requests.is_empty());
  assert!(r.matches(&normal[1]));
  let obs_before_retry: i64 = db
    .query_row("SELECT count(*) FROM issue_observations WHERE repo=?1 AND number=7", [ALPHA], |row| row.get(0))
    .unwrap();
  assert_eq!(obs_before_retry, 0, "failed completion must roll back issue_observations as well");
  trigger("DROP TRIGGER fail_completion");
  r.restart();
  r.fetch(1);
  r.respond(1, true);
  r.commit();
  let pending: i64 = db.query_row("SELECT count(*) FROM webhook_refetch", [], |row| row.get(0)).unwrap();
  assert_eq!(pending, 0);
  let applied: i64 = db.query_row("SELECT max(last_github_updated_at) FROM tasks", [], |row| row.get(0)).unwrap();
  assert_eq!(u64::try_from(applied).unwrap(), r.base + 1);
  let obs_after_retry: i64 = db
    .query_row("SELECT updated_at FROM issue_observations WHERE repo=?1 AND number=7", [ALPHA], |row| row.get(0))
    .unwrap();
  assert_eq!(u64::try_from(obs_after_retry).unwrap(), r.base + 1);
}

#[test]
fn disjoint_newer_deliveries_jointly_cover_a_prior_issue_set() {
  let mut r = Replay::new();
  for (id, numbers) in [(1, vec![7, 8]), (2, vec![7]), (3, vec![8])] {
    r.world.advance(1);
    let event =
      WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: numbers.into_iter().map(issue).collect() };
    let delivery = WebhookDelivery { delivery_id_hash: id, received_at: TimestampSecs::new(r.world.now), event };
    let requests = handle(&mut r.world, RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)));
    r.keep(requests);
  }
  let db = r.world.raw();
  let coverage = || -> String {
    db.query_row("SELECT covered_issues FROM webhook_refetch WHERE received_seq=1", [], |row| row.get(0)).unwrap()
  };
  for (id, n, expected) in [(2, 7, "[7]"), (3, 8, "[7,8]")] {
    r.fetch(id);
    let at = TimestampSecs::new(r.base + id);
    r.world.github.put_repo(RepoSnapshot {
      repo: repo(ALPHA),
      fetch_started_at: at,
      pull_requests: vec![],
      issues: vec![IssueSnapshot {
        number: issue(n),
        closed: false,
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: at,
      }],
    });
    r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
    r.commit();
    assert_eq!(coverage(), expected);
  }
  r.restart();
  r.fetch(1);
  r.world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "no new observation"));
  r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
  r.commit();
  let pending: i64 = db.query_row("SELECT count(*) FROM webhook_refetch", [], |row| row.get(0)).unwrap();
  assert_eq!(pending, 0);
}

#[test]
fn a_rejected_snapshot_cannot_apply_its_issue_labels() {
  let mut r = Replay::new();
  r.receive(1);
  r.fetch(1);
  r.respond(2, true);
  r.commit();
  r.receive(2);
  r.fetch(2);
  r.respond(1, true);
  let Some(RuntimeInput::Observation(ObservationInput::Refetched { result: Ok(snapshot), .. })) = &mut r.response
  else {
    panic!("snapshot response")
  };
  snapshot.issues[0].excluded_by_label = true;
  r.commit();
  let db = r.world.raw();
  let snapshot: (bool, i64) = db
    .query_row("SELECT excluded_by_label, (SELECT count(*) FROM webhook_refetch) FROM tasks", [], |row| {
      Ok((row.get(0)?, row.get(1)?))
    })
    .unwrap();
  assert_eq!(snapshot, (false, 1));
}

#[test]
fn owned_issue_closure_discharges_independently_after_restart() {
  assert!(pending_after_closed_issue(true).is_empty());
  assert!(pending_after_closed_issue(false).is_empty(), "closed issues without an owner need no task change");
}

fn pending_after_closed_issue(owned: bool) -> Vec<u64> {
  let mut r = Replay::new();
  let assigned = owned.then(|| {
    let task = r.world.enqueue(ALPHA, &[7]);
    r.world.timer(TimerInput::ScheduleRound);
    let epoch = r.world.lease_epoch(ALPHA, &task).expect("assigned");
    (task, epoch)
  });
  for id in [1, 2] {
    let event = WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: vec![issue(7)] };
    let receipt = WebhookDelivery { delivery_id_hash: id, received_at: TimestampSecs::new(r.world.now), event };
    let requests = handle(&mut r.world, RuntimeInput::Observation(ObservationInput::WebhookReceived(receipt)));
    r.keep(requests);
  }
  let at = TimestampSecs::new(r.world.now);
  r.world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: at,
    pull_requests: vec![],
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: true,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: at,
    }],
  });
  for id in [2, 1] {
    r.restart();
    r.fetch(id);
    r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
    r.commit();
  }
  r.restart();
  if let Some((task, epoch)) = assigned {
    assert_eq!(r.world.lease_epoch(ALPHA, &task), Some(epoch));
    assert_eq!(r.world.state(ALPHA, &task), worksteal_domain::TaskState::Assigned);
  }
  r.requests.keys().copied().collect()
}

fn issue_receipt(r: &mut Replay, id: u64, numbers: &[u64]) {
  let event =
    WebhookEvent::Reconcile { repo: repo(ALPHA), pr: None, issues: numbers.iter().copied().map(issue).collect() };
  let receipt = WebhookDelivery { delivery_id_hash: id, received_at: TimestampSecs::new(r.world.now), event };
  let requests = handle(&mut r.world, RuntimeInput::Observation(ObservationInput::WebhookReceived(receipt)));
  r.keep(requests);
}

fn issue_response(r: &mut Replay, id: u64, values: &[(u64, bool, u64)]) {
  prepare_issue_response(r, id, values);
  r.commit();
}

fn prepare_issue_response(r: &mut Replay, id: u64, values: &[(u64, bool, u64)]) {
  r.fetch(id);
  let issues = values
    .iter()
    .map(|&(n, closed, updated)| IssueSnapshot {
      number: issue(n),
      closed,
      updated_at: TimestampSecs::new(updated),
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
    })
    .collect();
  r.world.github.put_repo(RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(r.world.now),
    issues,
    pull_requests: vec![],
  });
  r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
}

#[test]
fn owned_issue_closure_partial_and_mixed_deliveries_recover_independently() {
  let mut r = Replay::new();
  let a = r.world.enqueue(ALPHA, &[7, 9]);
  r.world.timer(TimerInput::ScheduleRound);
  let lease = r.world.lease_epoch(ALPHA, &a).expect("assigned");
  let b = r.world.enqueue(ALPHA, &[8]);
  issue_receipt(&mut r, 1, &[8]);
  issue_receipt(&mut r, 2, &[7, 8, 9]);
  let at = r.world.now;
  issue_response(&mut r, 2, &[(7, true, at), (8, false, at)]);
  assert_eq!(r.world.task(ALPHA, &b).last_github_updated_at, Some(TimestampSecs::new(at)));
  r.restart();
  issue_response(&mut r, 1, &[]);
  r.restart();
  assert_eq!(r.requests.keys().copied().collect::<Vec<_>>(), vec![2]);
  issue_response(&mut r, 2, &[(7, true, at), (8, false, at), (9, true, at)]);
  r.restart();
  assert!(r.requests.is_empty());
  assert_eq!(r.world.lease_epoch(ALPHA, &a), Some(lease));
  assert_eq!(r.world.task(ALPHA, &a).linked_issues, vec![issue(7), issue(9)]);
  let db = r.world.raw();
  let lookup = |n| {
    db.query_row(
      "SELECT closed, task FROM issue_observations WHERE repo=?1 AND number=?2",
      rusqlite::params![ALPHA, n],
      |row| Ok((row.get::<_, bool>(0)?, row.get::<_, String>(1)?)),
    )
    .unwrap()
  };
  assert_eq!(lookup(7), (true, a.as_str().to_owned()));
  assert_eq!(lookup(9), (true, a.as_str().to_owned()));
  r.world.advance(1);
  issue_receipt(&mut r, 3, &[7]);
  issue_response(&mut r, 3, &[(7, false, at + 1), (9, true, at)]);
  assert!(!lookup(7).0);
  issue_receipt(&mut r, 4, &[7]);
  issue_response(&mut r, 4, &[(7, true, at), (9, true, at)]);
  r.restart();
  assert!(!lookup(7).0);
  assert!(r.requests.contains_key(&4));
}

#[test]
fn refetch_restart_pages_more_than_the_drive_limit() {
  let mut r = Replay::new();
  let db = r.world.raw();
  db.execute_batch(
    "BEGIN;
    WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10001)
      INSERT INTO webhook_dedup SELECT printf('acme/alpha:%016x',i),1,'fixture' FROM n;
    INSERT INTO webhook_refetch
      SELECT delivery_id,rowid,rowid,1,'acme/alpha',NULL,NULL,'[7]','[]',NULL,'[[1,0]]','[null]','[]' FROM webhook_dedup;
    COMMIT;",
  )
  .unwrap();
  r.restart();
  let first: Vec<_> = r.requests.keys().copied().collect();
  let first_len = first.len();
  assert!(!first.is_empty() && first_len < SyncDriver::MAX_STEPS);
  r.requests.clear();
  r.world.advance(6);
  let next = handle(&mut r.world, RuntimeInput::Timer(TimerInput::OutboxDue));
  r.keep(next);
  assert!(r.requests.keys().all(|id| !first.contains(id)));
  assert!(!r.requests.is_empty());
  let mut issued: std::collections::BTreeSet<_> = first.into_iter().chain(r.requests.keys().copied()).collect();
  for _ in 2..10001usize.div_ceil(first_len) {
    r.requests.clear();
    let next = handle(&mut r.world, RuntimeInput::Timer(TimerInput::OutboxDue));
    r.keep(next);
    issued.extend(r.requests.keys().copied());
  }
  assert_eq!(issued.len(), 10001);
}

mod observation_traces;

#[test]
fn poll_reopens_an_issue_before_an_older_webhook_result_arrives() {
  let mut r = Replay::new();
  r.world.enqueue(ALPHA, &[7]);
  r.world.timer(TimerInput::ScheduleRound);
  let old = r.world.now;
  issue_receipt(&mut r, 1, &[7]);
  issue_response(&mut r, 1, &[(7, true, old)]);
  r.world.advance(2);
  let now = TimestampSecs::new(r.world.now);
  let poll = RepoSnapshot {
    repo: repo(ALPHA),
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: now,
    }],
    pull_requests: vec![],
    fetch_started_at: now,
  };
  r.world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(poll)));
  r.restart();
  issue_receipt(&mut r, 2, &[7]);
  issue_response(&mut r, 2, &[(7, true, old)]);
  r.restart();
  assert!(r.requests.contains_key(&2));
  assert!(
    !r.world
      .raw()
      .query_row("SELECT closed FROM issue_observations WHERE number=7", [], |row| row.get::<_, bool>(0))
      .unwrap()
  );
}

#[test]
fn delayed_closed_refetch_started_before_reopen_does_not_overwrite_open_state() {
  let mut r = Replay::new();
  r.world.enqueue(ALPHA, &[7]);
  r.world.timer(TimerInput::ScheduleRound);
  let old = r.world.now;
  issue_receipt(&mut r, 1, &[7]);
  issue_response(&mut r, 1, &[(7, true, old)]);
  // Reopen より前に配送 2 を受領・取得して閉鎖応答を保持しておく。
  issue_receipt(&mut r, 2, &[7]);
  prepare_issue_response(&mut r, 2, &[(7, true, old)]);
  r.world.advance(2);
  let now = TimestampSecs::new(r.world.now);
  let poll = RepoSnapshot {
    repo: repo(ALPHA),
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: now,
    }],
    pull_requests: vec![],
    fetch_started_at: now,
  };
  r.world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(poll)));
  r.commit();
  r.restart();
  assert!(r.requests.contains_key(&2), "delayed closed refetch must remain pending");
  assert!(
    !r.world
      .raw()
      .query_row("SELECT closed FROM issue_observations WHERE number=7", [], |row| row.get::<_, bool>(0))
      .unwrap(),
    "delayed closed response must not revert reopened issue #7"
  );
}

#[test]
fn complementary_partial_responses_do_not_retire_their_mixed_delivery() {
  let mut r = Replay::new();
  let at = r.world.now;
  issue_receipt(&mut r, 1, &[7, 8]);
  issue_response(&mut r, 1, &[(7, true, at)]);
  r.restart();
  issue_response(&mut r, 1, &[(8, false, at)]);
  r.restart();
  assert!(r.requests.contains_key(&1));
  issue_response(&mut r, 1, &[(7, true, at), (8, false, at)]);
  r.restart();
  assert!(r.requests.is_empty());
}

#[test]
fn review_freshness_reopen_is_ordered_per_issue() {
  let mut r = Replay::new();
  let task = r.world.enqueue(ALPHA, &[7, 8]);
  r.world.timer(TimerInput::ScheduleRound);
  for (id, n, closed, at) in [(1, 8, true, 80), (2, 7, false, 100), (3, 8, false, 90), (4, 8, false, 90)] {
    issue_receipt(&mut r, id, &[n]);
    issue_response(&mut r, id, &[(n, closed, at)]);
    r.restart();
    assert!(r.requests.is_empty(), "pending {id}");
  }
  assert_eq!(r.world.task(ALPHA, &task).last_github_updated_at, Some(TimestampSecs::new(100)));
  assert_eq!(
    r.world
      .raw()
      .query_row("SELECT closed,updated_at FROM issue_observations WHERE number=8", [], |r| Ok((
        r.get::<_, bool>(0)?,
        r.get::<_, i64>(1)?
      )))
      .unwrap(),
    (false, 90)
  );
}

#[test]
fn review_freshness_sweep_rejects_an_older_closure() {
  let mut r = Replay::new();
  let task = r.world.enqueue(ALPHA, &[7]);
  r.world.timer(TimerInput::ScheduleRound);
  let epoch = r.world.lease_epoch(ALPHA, &task).unwrap().get();
  r.world.control(ControlInput::Report(ReportControl::ReportComplete {
    repo: repo(ALPHA),
    task: task.clone(),
    epoch,
    closed_issues: vec![],
  }));
  issue_receipt(&mut r, 1, &[7]);
  issue_response(&mut r, 1, &[(7, false, 100)]);
  r.restart();
  for (stamp, expected) in
    [(90, worksteal_domain::TaskState::AwaitingIssueClose), (110, worksteal_domain::TaskState::Completed)]
  {
    r.world.github.put_repo(RepoSnapshot {
      repo: repo(ALPHA),
      fetch_started_at: TimestampSecs::new(r.world.now),
      issues: vec![IssueSnapshot {
        number: issue(7),
        closed: true,
        updated_at: TimestampSecs::new(stamp),
        is_bug: false,
        excluded_by_label: true,
        parent: None,
        blocked_by: vec![],
      }],
      pull_requests: vec![],
    });
    if stamp == 110 {
      let db = r.world.raw();
      db.execute_batch(
        "CREATE TRIGGER abort_fact BEFORE INSERT ON issue_observations BEGIN SELECT RAISE(ABORT,'fixture'); END;",
      )
      .unwrap();
      assert!(r.world.timer(TimerInput::IssueCloseSweep).fatal.is_some());
      db.execute_batch("DROP TRIGGER abort_fact").unwrap();
      r.restart();
      assert_eq!(r.world.state(ALPHA, &task), worksteal_domain::TaskState::AwaitingIssueClose);
    }
    r.world.timer(TimerInput::IssueCloseSweep);
    r.restart();
    assert_eq!(r.world.state(ALPHA, &task), expected);
    assert_eq!(r.world.task(ALPHA, &task).excluded_by_label, stamp == 110);
    assert_eq!(
      r.world
        .raw()
        .query_row("SELECT closed,updated_at FROM issue_observations WHERE number=7", [], |row| Ok((
          row.get::<_, bool>(0)?,
          row.get::<_, i64>(1)?
        )))
        .unwrap(),
      if stamp == 90 { (false, 100) } else { (true, 110) }
    );
  }
}

#[test]
fn next_review_successful_reissue_applies_newer_fact() {
  let mut r = Replay::new();
  issue_receipt(&mut r, 1, &[8]);
  r.restart();
  issue_receipt(&mut r, 2, &[8]);
  issue_response(&mut r, 2, &[(8, false, 3)]);
  r.restart();
  issue_response(&mut r, 1, &[(8, true, 4)]);
  r.restart();
  assert!(r.requests.is_empty());
  assert_eq!(
    r.world
      .raw()
      .query_row("SELECT updated_at FROM issue_observations WHERE number=8", [], |row| row.get::<_, i64>(0))
      .unwrap(),
    4
  );
}

fn queued_or_blocked(blocked: bool) {
  let mut r = Replay::new();
  let control = TaskControl::Enqueue {
    repo: repo(ALPHA),
    linked_issues: vec![issue(7), issue(8)],
    parent_issue: None,
    blocked_by_issues: if blocked { vec![issue(99)] } else { vec![] },
    priority: worksteal_domain::PriorityTier::Normal,
  };
  let reply = r.world.control(ControlInput::Task(control));
  let [ControlReply::Enqueued(task)] = reply.replies.as_slice() else { panic!() };
  let before = r.world.task(ALPHA, task);
  assert_eq!(
    before.state,
    if blocked { worksteal_domain::TaskState::Blocked } else { worksteal_domain::TaskState::Queued }
  );
  for (id, n, closed, at) in [(1, 8, true, 80), (2, 7, false, 100), (3, 8, false, 90)] {
    issue_receipt(&mut r, id, &[n]);
    issue_response(&mut r, id, &[(n, closed, at)]);
    r.restart();
    assert!(r.requests.is_empty());
  }
  let db = r.world.raw();
  for (n, at) in [(7, 100), (8, 90)] {
    assert_eq!(
      db.query_row(
        "SELECT closed,updated_at,task FROM issue_observations WHERE repo=?1 AND number=?2",
        rusqlite::params![ALPHA, n],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))
      )
      .unwrap(),
      (false, at, task.as_str().to_owned())
    );
  }
  let after = r.world.task(ALPHA, task);
  assert_eq!(
    (after.state, after.blocked_by_issues, after.active_lease),
    (before.state, before.blocked_by_issues, before.active_lease)
  );
  assert_eq!(after.last_github_updated_at, Some(TimestampSecs::new(100)));
}
#[test]
fn next_review_queued() {
  queued_or_blocked(false);
}
#[test]
fn next_review_blocked() {
  queued_or_blocked(true);
}

fn report_wait(r: &mut Replay) -> TaskUlid {
  let task = r.world.enqueue(ALPHA, &[7]);
  r.world.timer(TimerInput::ScheduleRound);
  let epoch = r.world.lease_epoch(ALPHA, &task).unwrap().get();
  let pr = PrNumber::new(42).unwrap();
  r.world.control(ControlInput::Report(ReportControl::ReportStatus {
    repo: repo(ALPHA),
    task: task.clone(),
    epoch,
    pr: Some(pr),
  }));
  r.world.control(ControlInput::Report(ReportControl::ReportComplete {
    repo: repo(ALPHA),
    task: task.clone(),
    epoch,
    closed_issues: vec![],
  }));
  task
}

fn open_pr_snapshot(at: TimestampSecs, closed: bool) -> RepoSnapshot {
  RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: at,
    issues: vec![IssueSnapshot {
      number: issue(7),
      closed,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: vec![],
      updated_at: at,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: PrNumber::new(42).unwrap(),
      state: ObservedGitHubState::Open,
      closing_issues: vec![issue(7)],
      head_ref_name: None,
      updated_at: at,
    }],
  }
}

fn put_open_pr(r: &mut Replay, closed: bool) {
  r.world.github.put_repo(open_pr_snapshot(TimestampSecs::new(r.world.now), closed));
}

#[test]
fn next_review_report_wait_with_open_pr() {
  let mut r = Replay::new();
  let task = report_wait(&mut r);
  r.restart();
  r.world.advance(121);
  for closed in [false, true] {
    put_open_pr(&mut r, closed);
    r.world.timer(TimerInput::IssueCloseSweep);
    r.restart();
    r.world.advance(1);
    assert_eq!(r.world.notifier.delivered().len(), 1);
  }
  assert_eq!(r.world.state(ALPHA, &task), worksteal_domain::TaskState::Completed);
}

#[test]
fn next_review_reissue_storage_failure_preserves_obligation() {
  let mut r = Replay::new();
  issue_receipt(&mut r, 1, &[8]);
  r.fetch(1);
  r.world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "offline"));
  r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
  r.commit();
  issue_receipt(&mut r, 2, &[8]);
  issue_response(&mut r, 2, &[(8, false, 3)]);
  r.restart();
  prepare_issue_response(&mut r, 1, &[(8, true, 4)]);
  let db = r.world.raw();
  db.execute_batch(
    "CREATE TRIGGER reject_new_fact BEFORE INSERT ON issue_observations BEGIN SELECT RAISE(ABORT,'fixture'); END;",
  )
  .unwrap();
  let failed = r
    .world
    .core
    .as_mut()
    .unwrap()
    .handle(RuntimeEnvelope { now: TimestampSecs::new(r.world.now), input: r.response.take().unwrap() });
  assert!(failed.fatal.is_some());
  db.execute_batch("DROP TRIGGER reject_new_fact").unwrap();
  r.restart();
  assert!(r.requests.contains_key(&1));
  assert_eq!(db.query_row("SELECT updated_at FROM issue_observations", [], |row| row.get::<_, i64>(0)).unwrap(), 3);
  issue_response(&mut r, 1, &[(8, true, 4)]);
  r.restart();
  assert!(r.requests.is_empty());
  assert_eq!(db.query_row("SELECT updated_at FROM issue_observations", [], |row| row.get::<_, i64>(0)).unwrap(), 4);
}

#[test]
fn next_review_empty_poll_does_not_advance_commit_seq() {
  let mut r = Replay::new();
  let db = r.world.raw();
  let seq = || db.query_row("SELECT commit_seq FROM scheduler_meta", [], |row| row.get::<_, i64>(0)).unwrap();
  let before = seq();
  let poll = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: TimestampSecs::new(r.world.now),
    issues: vec![],
    pull_requests: vec![],
  };
  r.world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(poll)));
  assert_eq!(seq(), before);
}

fn edited_pr(r: &mut Replay) {
  let raw = b"POST /webhook HTTP/1.1\r\nX-GitHub-Event: pull_request\r\nX-GitHub-Delivery: edit-42\r\nContent-Length: 0\r\n\r\n";
  let HeadParse::Complete { head, .. } = parse_head(raw, &HttpLimits::default()) else { panic!("invalid headers") };
  let body =
    br##"{"action":"edited","repository":{"full_name":"acme/alpha"},"pull_request":{"number":42,"body":"Closes #7"}}"##;
  let receipt = classify_webhook(&head, body, TimestampSecs::new(r.world.now)).unwrap();
  let requests = handle(&mut r.world, RuntimeInput::Observation(ObservationInput::WebhookReceived(receipt)));
  r.keep(requests);
}

fn retry_edited_pr(r: &mut Replay) {
  r.fetch(delivery_id_hash("edit-42"));
  r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
  r.commit();
}

#[test]
fn edited_pr_while_waiting_records_open_and_finishes_delivery() {
  let mut r = Replay::new();
  let task = report_wait(&mut r);
  edited_pr(&mut r);
  put_open_pr(&mut r, false);
  retry_edited_pr(&mut r);
  r.restart();
  assert!(r.requests.is_empty(), "complete OPEN PR and issue left a pending delivery");
  assert_eq!(r.world.state(ALPHA, &task), worksteal_domain::TaskState::AwaitingIssueClose);
  let db = r.world.raw();
  let fact: (bool, String) = db
    .query_row("SELECT closed, task FROM issue_observations WHERE number=7", [], |row| Ok((row.get(0)?, row.get(1)?)))
    .unwrap();
  assert_eq!(fact, (false, task.as_str().to_owned()));
}

#[test]
fn edited_pr_pending_at_completion_cannot_enqueue_after_restart() {
  let mut r = Replay::new();
  let task = report_wait(&mut r);
  edited_pr(&mut r);
  put_open_pr(&mut r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  r.restart();
  assert_eq!(r.world.state(ALPHA, &task), worksteal_domain::TaskState::Completed);
  retry_edited_pr(&mut r);
  r.restart();
  edited_pr(&mut r);
  let db = r.world.raw();
  let count: i64 = db.query_row("SELECT count(*) FROM tasks", [], |row| row.get(0)).unwrap();
  assert_eq!(count, 1, "the pending delivery created another task");
  assert!(r.requests.is_empty());
  let owner: String = db.query_row("SELECT task FROM issue_observations WHERE number=7", [], |row| row.get(0)).unwrap();
  assert_eq!(owner, task.as_str());
  issue_receipt(&mut r, 50, &[8]);
  issue_response(&mut r, 50, &[(8, false, 50)]);
  r.restart();
  assert!(r.requests.is_empty());
  assert_eq!(db.query_row("SELECT count(*) FROM tasks", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
}

#[test]
fn edited_pr_partial_response_and_failed_save_preserve_delivery() {
  let mut r = Replay::new();
  let task = report_wait(&mut r);
  edited_pr(&mut r);
  let mut partial = open_pr_snapshot(TimestampSecs::new(r.world.now), false);
  partial.issues.clear();
  r.world.github.put_repo(partial);
  retry_edited_pr(&mut r);
  r.restart();
  assert!(r.requests.contains_key(&delivery_id_hash("edit-42")));
  let db = r.world.raw();
  db.execute_batch(
    "CREATE TRIGGER reject_receipt_delete BEFORE DELETE ON webhook_refetch BEGIN SELECT RAISE(ABORT,'fixture'); END;",
  )
  .unwrap();
  put_open_pr(&mut r, true);
  r.fetch(delivery_id_hash("edit-42"));
  let input = execute(&mut r.world, r.fetching.take().unwrap());
  let failed = r.world.core.as_mut().unwrap().handle(RuntimeEnvelope { now: TimestampSecs::new(r.world.now), input });
  assert!(failed.fatal.is_some());
  db.execute_batch("DROP TRIGGER reject_receipt_delete").unwrap();
  r.restart();
  assert_eq!(r.world.state(ALPHA, &task), worksteal_domain::TaskState::AwaitingIssueClose);
  assert_eq!(db.query_row("SELECT count(*) FROM issue_observations", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
  retry_edited_pr(&mut r);
  r.restart();
  assert!(r.requests.is_empty());
  assert_eq!(r.world.state(ALPHA, &task), worksteal_domain::TaskState::Completed);
}

fn edited_pr_successor(r: &mut Replay) {
  let receipt = WebhookDelivery {
    delivery_id_hash: 3,
    received_at: TimestampSecs::new(r.world.now),
    event: WebhookEvent::Reconcile { repo: repo(ALPHA), pr: Some(PrNumber::new(42).unwrap()), issues: vec![] },
  };
  let requests = handle(&mut r.world, RuntimeInput::Observation(ObservationInput::WebhookReceived(receipt)));
  r.keep(requests);
  r.fetch(3);
  r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
  r.commit();
}

fn switched_owner(r: &mut Replay) -> TaskUlid {
  let t = report_wait(r);
  edited_pr(r);
  put_open_pr(r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  assert_eq!(r.world.state(ALPHA, &t), worksteal_domain::TaskState::Completed);
  r.world.advance(10);
  let u = report_wait(r);
  assert_ne!(u, t);
  put_open_pr(r, false);
  edited_pr_successor(r);
  r.restart();
  assert!(r.requests.is_empty(), "all-reassigned delivery must not keep retrying");
  let pending: i64 = r.world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |row| row.get(0)).unwrap();
  assert_eq!(pending, 1, "transfer history row must remain in webhook_refetch");
  assert_eq!(r.world.state(ALPHA, &u), worksteal_domain::TaskState::AwaitingIssueClose);
  let owner: String =
    r.world.raw().query_row("SELECT task FROM issue_observations WHERE number=7", [], |row| row.get(0)).unwrap();
  assert_eq!(owner, u.as_str());
  u
}

#[test]
fn receipt_owner_does_not_copy_successor_marks() {
  let mut r = Replay::new();
  switched_owner(&mut r);
  let marks: (bool, String) = r
    .world
    .raw()
    .query_row("SELECT covered_pr_task IS NOT NULL, covered_issues FROM webhook_refetch", [], |row| {
      Ok((row.get(0)?, row.get(1)?))
    })
    .unwrap();
  assert_eq!(marks, (false, "[]".to_owned()));
}

fn failed_edit(r: &mut Replay) {
  r.world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "offline"));
  retry_edited_pr(r);
  r.restart();
}

#[test]
fn receipt_owner_failure_does_not_discharge_another_tasks_order() {
  for complete in [false, true] {
    let mut r = Replay::new();
    let u = switched_owner(&mut r);
    edited_pr(&mut r);
    if complete {
      r.world.advance(1);
      put_open_pr(&mut r, true);
      r.world.timer(TimerInput::IssueCloseSweep);
      assert_eq!(r.world.state(ALPHA, &u), worksteal_domain::TaskState::Completed);
    }
    // Simulate marks already present before recovery. Consumption must validate the stored facts as well.
    r.world.raw().execute("UPDATE webhook_refetch SET covered_pr_task=task,covered_issues='[7]'", []).unwrap();
    r.restart();
    assert!(r.requests.is_empty(), "all-reassigned delivery stays out of normal retry");
    let count: i64 = r
      .world
      .raw()
      .query_row(
        "SELECT count(*) FROM webhook_refetch WHERE delivery_id=?1",
        [format!("{ALPHA}:{:016x}", delivery_id_hash("edit-42"))],
        |row| row.get(0),
      )
      .unwrap();
    assert_eq!(count, 1, "E2 disappeared with U completed={complete}");
  }
}

#[test]
fn receipt_owner_reuses_same_tasks_evidence() {
  let mut r = Replay::new();
  report_wait(&mut r);
  edited_pr(&mut r);
  r.world.advance(1);
  put_open_pr(&mut r, false);
  edited_pr_successor(&mut r);
  r.restart();
  failed_edit(&mut r);
  assert!(r.requests.is_empty());
}

#[test]
fn receipt_owner_success_after_successor_completed_preserves_successors_fact() {
  let mut r = Replay::new();
  let u = switched_owner(&mut r);
  r.world.advance(1);
  put_open_pr(&mut r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  r.restart();
  assert!(r.requests.is_empty(), "all-reassigned delivery must not retry after successor completes");
  let owner: String =
    r.world.raw().query_row("SELECT task FROM issue_observations WHERE number=7", [], |row| row.get(0)).unwrap();
  assert_eq!(owner, u.as_str(), "E2 relabelled U's closure as T's");
  let count: i64 = r
    .world
    .raw()
    .query_row(
      "SELECT count(*) FROM webhook_refetch WHERE delivery_id=?1",
      [format!("{ALPHA}:{:016x}", delivery_id_hash("edit-42"))],
      |row| row.get(0),
    )
    .unwrap();
  assert_eq!(count, 1);
}

#[test]
fn receipt_owner_mixed_targets_keep_only_matching_evidence() {
  let mut r = Replay::new();
  let t = report_wait(&mut r);
  let v = r.world.enqueue(ALPHA, &[8]);
  issue_receipt(&mut r, 1, &[7, 8]);
  put_open_pr(&mut r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  assert_eq!(r.world.state(ALPHA, &t), worksteal_domain::TaskState::Completed);
  let u = r.world.enqueue(ALPHA, &[7]);
  r.world.advance(2);
  issue_receipt(&mut r, 3, &[7, 8]);
  let at = r.world.now;
  issue_response(&mut r, 3, &[(7, false, at), (8, false, at)]);
  r.restart();
  let db = r.world.raw();
  let marks: String = db.query_row("SELECT covered_issues FROM webhook_refetch", [], |row| row.get(0)).unwrap();
  assert_eq!(marks, "[8]");
  for (number, owner) in [(7, u), (8, v)] {
    let stored: String =
      db.query_row("SELECT task FROM issue_observations WHERE number=?1", [number], |row| row.get(0)).unwrap();
    assert_eq!(stored, owner.as_str());
  }
  r.world.advance(1);
  let next = r.world.now;
  issue_response(&mut r, 1, &[(7, true, next), (8, true, next)]);
  r.restart();
  assert!(r.requests.contains_key(&1));
  let facts: (bool,bool)=db.query_row("SELECT (SELECT closed FROM issue_observations WHERE number=7),(SELECT closed FROM issue_observations WHERE number=8)",[],|row|Ok((row.get(0)?,row.get(1)?))).unwrap();
  assert_eq!(facts, (false, true));
}

#[test]
fn receipt_owner_matching_issue_fact_cannot_cover_another_tasks_pr() {
  let mut r = Replay::new();
  report_wait(&mut r);
  edited_pr(&mut r);
  put_open_pr(&mut r, false);
  edited_pr_successor(&mut r);
  let other = r.world.enqueue(ALPHA, &[8]);
  r.world.raw().execute("UPDATE webhook_refetch SET covered_pr_task=?1", [other.as_str()]).unwrap();
  r.restart();
  failed_edit(&mut r);
  assert!(r.requests.contains_key(&delivery_id_hash("edit-42")));
}

fn coowned_after_receipt(r: &mut Replay, request: &[u64], closed_before: bool, awaiting: bool) -> TaskUlid {
  let t = report_wait(r);
  let v = r.world.enqueue(ALPHA, &[8]);
  r.world.timer(TimerInput::ScheduleRound);
  let epoch = r.world.lease_epoch(ALPHA, &v).unwrap().get();
  r.world.control(ControlInput::Report(ReportControl::ReportStatus {
    repo: repo(ALPHA),
    task: v.clone(),
    epoch,
    pr: Some(PrNumber::new(43).unwrap()),
  }));
  assert_eq!(r.world.task(ALPHA, &v).pr_number, Some(PrNumber::new(43).unwrap()));
  issue_receipt(r, 2, request);
  put_open_pr(r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  assert_eq!(r.world.state(ALPHA, &t), worksteal_domain::TaskState::Completed);
  r.world.advance(2);
  let mut poll = open_pr_snapshot(TimestampSecs::new(r.world.now), closed_before);
  let mut eight = poll.issues[0].clone();
  eight.number = issue(8);
  eight.closed = false;
  poll.issues.push(eight);
  poll.pull_requests[0].number = PrNumber::new(43).unwrap();
  poll.pull_requests[0].closing_issues = vec![issue(7), issue(8)];
  r.world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(poll)));
  assert_eq!(r.world.task(ALPHA, &v).linked_issues, vec![issue(7), issue(8)]);
  if awaiting {
    r.world.control(ControlInput::Report(ReportControl::ReportComplete {
      repo: repo(ALPHA),
      task: v.clone(),
      epoch,
      closed_issues: vec![],
    }));
  }
  r.restart();
  v
}

fn coowned_result(reverse: bool, closed_before: bool) {
  let mut r = Replay::new();
  let numbers = if reverse { [8, 7] } else { [7, 8] };
  let v = coowned_after_receipt(&mut r, &numbers, closed_before, closed_before);
  let seen = r.world.now;
  r.world.advance(1);
  let next = r.world.now;
  let mut values = [(7, true, next), (8, true, next)];
  if !reverse {
    values.reverse();
  }
  issue_response(&mut r, 2, &values);
  r.restart();
  issue_receipt(&mut r, 2, &numbers);
  assert!(r.requests.contains_key(&2));
  let db = r.world.raw();
  let fact = |number| {
    db.query_row("SELECT task,closed,updated_at FROM issue_observations WHERE number=?1", [number], |row| {
      Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?, u64::try_from(row.get::<_, i64>(2)?).unwrap()))
    })
    .unwrap()
  };
  assert_eq!(fact(7), (v.as_str().to_owned(), closed_before, seen));
  assert_eq!(fact(8), (v.as_str().to_owned(), true, next));
  let expected =
    if closed_before { worksteal_domain::TaskState::AwaitingIssueClose } else { worksteal_domain::TaskState::Assigned };
  assert_eq!(r.world.state(ALPHA, &v), expected);
}

#[test]
fn coowned_mixed_delivery_progresses_in_response_order_8_7() {
  coowned_result(false, false);
}

#[test]
fn coowned_mixed_delivery_progresses_in_response_order_7_8() {
  coowned_result(true, true);
}

#[test]
fn coowned_failed_partial_save_and_stale_retry_keep_the_obligation() {
  let mut r = Replay::new();
  let v = coowned_after_receipt(&mut r, &[7, 8], true, true);
  let old = r.world.now;
  r.world.advance(1);
  let now = r.world.now;
  let db = r.world.raw();
  let eight =
    || db.query_row("SELECT closed FROM issue_observations WHERE number=8", [], |row| row.get::<_, bool>(0)).unwrap();
  db.execute_batch("CREATE TRIGGER reject_eight BEFORE INSERT ON issue_observations WHEN NEW.number=8 BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
  prepare_issue_response(&mut r, 2, &[(8, true, now)]);
  let failed = r
    .world
    .core
    .as_mut()
    .unwrap()
    .handle(RuntimeEnvelope { now: TimestampSecs::new(now), input: r.response.take().unwrap() });
  assert!(failed.fatal.is_some());
  db.execute_batch("DROP TRIGGER reject_eight").unwrap();
  r.restart();
  assert!(!eight());
  issue_response(&mut r, 2, &[(8, true, old - 1)]);
  r.restart();
  assert!(!eight());
  issue_response(&mut r, 2, &[(8, true, now)]);
  r.restart();
  assert!(eight());
  assert!(r.requests.contains_key(&2));
  assert_eq!(r.world.state(ALPHA, &v), worksteal_domain::TaskState::AwaitingIssueClose);
}

#[test]
fn coowned_later_receipt_for_current_owner_can_verify_all_closures() {
  let mut r = Replay::new();
  let v = coowned_after_receipt(&mut r, &[8, 7], false, true);
  r.world.advance(1);
  issue_receipt(&mut r, 3, &[8, 7]);
  let now = r.world.now;
  issue_response(&mut r, 3, &[(7, true, now), (8, true, now)]);
  r.restart();
  assert_eq!(r.world.state(ALPHA, &v), worksteal_domain::TaskState::Completed);
  assert_eq!(r.requests.keys().copied().collect::<Vec<_>>(), vec![2]);
}

fn after_successor_completion(r: &mut Replay) -> TaskUlid {
  let v = coowned_after_receipt(r, &[8, 7], false, true);
  r.world.advance(1);
  issue_receipt(r, 3, &[7, 8]);
  let now = r.world.now;
  issue_response(r, 3, &[(7, true, now), (8, true, now)]);
  r.restart();
  assert_eq!(r.world.state(ALPHA, &v), worksteal_domain::TaskState::Completed);
  assert_eq!(r.requests.keys().copied().collect::<Vec<_>>(), vec![2]);
  v
}

fn unowned_poll(r: &mut Replay) {
  let mut snapshot = open_pr_snapshot(TimestampSecs::new(r.world.now), true);
  snapshot.pull_requests.clear();
  r.world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snapshot)));
}

fn unowned_history(poll: bool) {
  let mut r = Replay::new();
  let v = after_successor_completion(&mut r);
  let db = r.world.raw();
  for id in [4, 5] {
    r.world.advance(1);
    let at = r.world.now;
    if poll {
      unowned_poll(&mut r);
    } else {
      issue_receipt(&mut r, id, &[7]);
      issue_response(&mut r, id, &[(7, true, at)]);
    }
    r.restart();
    assert_eq!(r.requests.keys().copied().collect::<Vec<_>>(), vec![2]);
    let owner: Option<String> =
      db.query_row("SELECT task FROM issue_observations WHERE number=7", [], |row| row.get(0)).unwrap();
    assert_eq!(owner, None);
  }
  // 取得失敗でも他の配送の適用印だけで旧配送を確定しない。
  r.fetch(2);
  r.world.github.fail_next(PortError::new(PortErrorKind::Unavailable, "offline"));
  r.response = Some(execute(&mut r.world, r.fetching.take().unwrap()));
  r.commit();
  r.restart();
  issue_receipt(&mut r, 2, &[7, 8]);
  assert_eq!(r.requests.keys().copied().collect::<Vec<_>>(), vec![2]);
  let last_unowned = r.world.now;
  r.world.advance(1);
  let now = r.world.now;
  issue_response(&mut r, 2, &[(7, true, now), (8, true, now)]);
  r.restart();
  let fact = |number| {
    db.query_row("SELECT task,closed,updated_at FROM issue_observations WHERE number=?1", [number], |row| {
      Ok((row.get::<_, Option<String>>(0)?, row.get::<_, bool>(1)?, row.get::<_, i64>(2)?))
    })
    .unwrap()
  };
  assert_eq!(
    (r.requests.contains_key(&2), fact(7), fact(8)),
    (true, (None, true, last_unowned as i64), (Some(v.as_str().to_owned()), true, now as i64))
  );
}

#[test]
fn unowned_webhooks_preserve_historical_transfer() {
  unowned_history(false);
}

#[test]
fn unowned_poll_input_preserves_historical_transfer() {
  unowned_history(true);
}

#[test]
fn unowned_observation_without_a_transfer_allows_original_receipt_to_finish() {
  let mut r = Replay::new();
  let t = report_wait(&mut r);
  issue_receipt(&mut r, 2, &[7]);
  put_open_pr(&mut r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  assert_eq!(r.world.state(ALPHA, &t), worksteal_domain::TaskState::Completed);
  r.world.advance(1);
  unowned_poll(&mut r);
  r.restart();
  r.world.advance(1);
  let at = r.world.now;
  issue_response(&mut r, 2, &[(7, true, at)]);
  r.restart();
  assert!(r.requests.is_empty());
  let owner: String =
    r.world.raw().query_row("SELECT task FROM issue_observations WHERE number=7", [], |r| r.get(0)).unwrap();
  assert_eq!(owner, t.as_str());
}

#[test]
fn unowned_transfer_history_commits_with_the_new_owner() {
  let mut r = Replay::new();
  report_wait(&mut r);
  issue_receipt(&mut r, 2, &[7]);
  put_open_pr(&mut r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  let db = r.world.raw();
  let history =
    || db.query_row("SELECT reassigned_issues FROM webhook_refetch", [], |r| r.get::<_, String>(0)).unwrap();
  db.execute_batch(
    "CREATE TRIGGER fail_transfer BEFORE UPDATE ON webhook_refetch BEGIN SELECT RAISE(ABORT,'fixture'); END;",
  )
  .unwrap();
  let input = TaskControl::Enqueue {
    repo: repo(ALPHA),
    linked_issues: vec![issue(7)],
    parent_issue: None,
    blocked_by_issues: vec![],
    priority: worksteal_domain::PriorityTier::Normal,
  };
  assert!(r.world.control(ControlInput::Task(input)).fatal.is_some());
  db.execute_batch("DROP TRIGGER fail_transfer").unwrap();
  r.restart();
  assert_eq!(db.query_row("SELECT count(*) FROM tasks", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
  assert_eq!(history(), "[]");
  r.world.enqueue(ALPHA, &[7]);
  r.restart();
  assert_eq!(history(), "[7]");
}

#[test]
fn unowned_poll_after_one_step_merge_keeps_the_transfer() {
  let mut r = Replay::new();
  let t = report_wait(&mut r);
  issue_receipt(&mut r, 2, &[7]);
  put_open_pr(&mut r, true);
  r.world.timer(TimerInput::IssueCloseSweep);
  assert_eq!(r.world.state(ALPHA, &t), worksteal_domain::TaskState::Completed);
  r.world.advance(1);
  let mut merged = open_pr_snapshot(TimestampSecs::new(r.world.now), true);
  merged.pull_requests[0].number = PrNumber::new(43).unwrap();
  merged.pull_requests[0].state = ObservedGitHubState::Merged;
  r.world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(merged)));
  assert_eq!(
    r.world
      .raw()
      .query_row("SELECT count(*) FROM tasks WHERE state='Completed'", [], |row| row.get::<_, i64>(0))
      .unwrap(),
    2
  );
  r.world.advance(1);
  unowned_poll(&mut r);
  r.restart();
  assert!(!r.requests.contains_key(&2), "all-reassigned delivery must not keep retrying");
  let reassigned: String = r
    .world
    .raw()
    .query_row(
      "SELECT reassigned_issues FROM webhook_refetch WHERE delivery_id=?1",
      [format!("{ALPHA}:{:016x}", 2u64)],
      |row| row.get(0),
    )
    .unwrap();
  assert_eq!(reassigned, "[7]", "transfer history must be preserved after unowned poll");
}
