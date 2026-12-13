//! 独立モデルの操作列をShellに入力し、各位置のSQLite・タスク・リースを読む。
use super::*;
use rusqlite::OptionalExtension;

const BETA: &str = "acme/beta";

#[derive(Clone, Copy, Debug)]
struct Job {
  tag: &'static str,
  id: u64,
  stamp: u64,
  targets: &'static [u64],
  repo: &'static str,
}
const JOBS: [Job; 8] = [
  Job { tag: "SingleA", id: 1, stamp: 1, targets: &[11], repo: ALPHA },
  Job { tag: "BaselineB", id: 2, stamp: 1, targets: &[12], repo: ALPHA },
  Job { tag: "FirstB", id: 3, stamp: 2, targets: &[12], repo: ALPHA },
  Job { tag: "Mixed", id: 4, stamp: 3, targets: &[11, 12], repo: ALPHA },
  Job { tag: "LastB", id: 5, stamp: 4, targets: &[12], repo: ALPHA },
  Job { tag: "Foreign", id: 6, stamp: 1, targets: &[11], repo: BETA },
  Job { tag: "Unavailable", id: 7, stamp: 1, targets: &[99], repo: ALPHA },
  Job { tag: "CrossTask", id: 8, stamp: 3, targets: &[12, 99], repo: ALPHA },
];
fn job(tag: &str) -> Job {
  *JOBS.iter().find(|j| j.tag == tag).unwrap()
}

struct Fixture {
  r: Replay,
  task: TaskUlid,
  epoch: u64,
  worker: WorkerId,
  held: BTreeMap<u64, PortRequest>,
}
impl Fixture {
  fn new(state: &Value) -> Self {
    let mut world = World::start(&[RepoSpec::new(ALPHA, 2), RepoSpec::new(BETA, 1)], false);
    let links: Vec<_> = state["t"]["links"]["#set"].as_array().unwrap().iter().map(|i| number(&i["number"])).collect();
    let task = world.enqueue(ALPHA, &links);
    world.timer(TimerInput::ScheduleRound);
    let epoch = world.lease_epoch(ALPHA, &task).unwrap().get();
    let worker = world.task_worker(ALPHA, &task);
    // #99 の所属は閉鎖確認待ち。他の所属 Issue #100 の開閉は確認できない。
    let unavailable = world.enqueue(ALPHA, &[99, 100]);
    world.timer(TimerInput::ScheduleRound);
    let second_epoch = world.lease_epoch(ALPHA, &unavailable).unwrap().get();
    world.control(ControlInput::Report(ReportControl::ReportComplete {
      repo: repo(ALPHA),
      task: unavailable,
      epoch: second_epoch,
      closed_issues: vec![],
    }));
    if state["t"]["phase"]["tag"] == "InMergeQueue" {
      world.control(ControlInput::Report(ReportControl::ReportStatus {
        repo: repo(ALPHA),
        task: task.clone(),
        epoch,
        pr: Some(PrNumber::new(42).unwrap()),
      }));
      queue_event(&mut world, 90, ObservedGitHubState::InMergeQueue);
    }
    let base = world.now;
    let r = Replay { world, base, requests: BTreeMap::new(), fetching: None, response: None };
    Self { r, task, epoch, worker, held: BTreeMap::new() }
  }

  fn receive(&mut self, j: Job) {
    let r = &mut self.r;
    let event =
      WebhookEvent::Reconcile { repo: repo(j.repo), pr: None, issues: j.targets.iter().copied().map(issue).collect() };
    let receipt = WebhookDelivery { delivery_id_hash: j.id, received_at: TimestampSecs::new(r.world.now), event };
    let requests = handle(&mut r.world, RuntimeInput::Observation(ObservationInput::WebhookReceived(receipt)));
    r.keep(requests);
  }

  fn fetch(&mut self, j: Job) {
    self.r.fetch(j.id);
    self.held.insert(j.id, self.r.fetching.take().unwrap());
  }

  fn response(&mut self, j: Job, mode: &str) {
    let r = &mut self.r;
    let request = self.held.get(&j.id).unwrap().clone();
    let values = j
      .targets
      .iter()
      .copied()
      .filter(|n| match mode {
        | "empty" => false,
        | "partial" => *n == j.targets[0],
        | _ => true,
      })
      .map(|n| IssueSnapshot {
        number: issue(n),
        closed: !(n == 12 && j.stamp == 3),
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: vec![],
        updated_at: TimestampSecs::new(if mode == "staleB" && n == 12 { r.base - 1 } else { r.base + j.stamp }),
      })
      .collect();
    r.world.github.put_repo(RepoSnapshot {
      repo: repo(j.repo),
      issues: values,
      pull_requests: vec![],
      fetch_started_at: TimestampSecs::new(r.world.now),
    });
    let mut response = execute(&mut r.world, request);
    if let RuntimeInput::Observation(ObservationInput::Refetched { delivery, generation, .. }) = &mut response {
      match mode {
        | "wrongKey" => delivery.hash = job("FirstB").id,
        | "wrongGen" => *generation = generation.saturating_sub(1),
        | _ => {
          self.held.remove(&j.id);
        },
      }
    }
    let db = r.world.raw();
    if mode == "fail" {
      db.execute_batch("CREATE TRIGGER reject_observation BEFORE INSERT ON issue_observations BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
      let out = r
        .world
        .core
        .as_mut()
        .unwrap()
        .handle(RuntimeEnvelope { now: TimestampSecs::new(r.world.now), input: response });
      assert!(out.fatal.is_some());
      db.execute_batch("DROP TRIGGER reject_observation").unwrap();
    } else {
      let requests = handle(&mut r.world, response);
      r.keep(requests);
    }
  }

  fn matches(&self, state: &Value) -> bool {
    let w = &self.r.world;
    let db = w.raw();
    let task = w.task(ALPHA, &self.task);
    let model = &state["t"];
    let phase = model["phase"]["tag"].as_str().unwrap();
    if format!("{:?}", task.state) != phase || task.excluded_by_label || task.excluded_locally {
      return false;
    }
    let links: Vec<_> =
      model["links"]["#set"].as_array().unwrap().iter().map(|v| issue(number(&v["number"]))).collect();
    let warned: Vec<_> = w
      .notifier
      .delivered()
      .iter()
      .filter_map(|message| match &message.body {
        | LieutenantNotice::Escalated { task, unclosed_issues, .. } if task == &self.task => {
          Some(unclosed_issues.clone())
        },
        | _ => None,
      })
      .flatten()
      .collect();
    let expected_warnings: Vec<_> =
      model["warned"]["#set"].as_array().unwrap().iter().map(|v| issue(number(&v["number"]))).collect();
    if warned != expected_warnings || w.orca.calls().iter().any(|call| matches!(call, OrcaCall::Stop(_))) {
      return false;
    }
    if task.linked_issues != links {
      return false;
    }
    if number(&model["worker"]) == 4 {
      if w.lease_epoch(ALPHA, &self.task).map(|e| e.get()) != Some(self.epoch)
        || w.task_worker(ALPHA, &self.task) != self.worker
      {
        return false;
      }
    } else if task.active_lease.is_some() {
      return false;
    }
    for (field, table) in [("pending", "webhook_refetch"), ("seen", "webhook_dedup")] {
      for j in JOBS {
        let id = format!("{}:{:016x}", j.repo, j.id);
        let sql = format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE delivery_id=?1)");
        let present: bool = db.query_row(&sql, [id], |row| row.get(0)).unwrap();
        let expected = state["inbox"][field]["#set"].as_array().unwrap().iter().any(|v| v["tag"] == j.tag);
        if present != expected {
          return false;
        }
      }
    }
    for pair in state["facts"]["#map"].as_array().unwrap() {
      let key = &pair[0];
      let expected = &pair[1];
      let repo_name = if number(&key["repo"]) == 1 { ALPHA } else { BETA };
      let n = number(&key["number"]);
      let row: Option<(bool, u64, Option<String>)> = db
        .query_row(
          "SELECT closed,updated_at,task FROM issue_observations WHERE repo=?1 AND number=?2",
          rusqlite::params![repo_name, i64::try_from(n).unwrap()],
          |r| Ok((r.get(0)?, u64::try_from(r.get::<_, i64>(1)?).unwrap(), r.get(2)?)),
        )
        .optional()
        .unwrap();
      let (closed, stamp, owner) = row.clone().unwrap_or((false, self.r.base, None));
      if closed != expected["closed"].as_bool().unwrap() || stamp != self.r.base + number(&expected["stamp"]) {
        return false;
      }
      if (row.is_some() || stamp > self.r.base)
        && owner.as_deref() != ((number(&key["task"]) == 7).then(|| self.task.as_str()))
      {
        return false;
      }
    }
    true
  }
}

fn queue_event(w: &mut World, id: u64, state: ObservedGitHubState) {
  let at = TimestampSecs::new(w.now);
  w.drive(RuntimeInput::Observation(ObservationInput::WebhookReceived(WebhookDelivery {
    delivery_id_hash: id,
    received_at: at,
    event: WebhookEvent::MergeQueue { repo: repo(ALPHA), pr: PrNumber::new(42).unwrap(), state, at },
  })));
}

impl Fixture {
  fn stored_issues(&self) -> Vec<IssueSnapshot> {
    let w = &self.r.world;
    let db = w.raw();
    let mut stmt = db
      .prepare("SELECT number,closed,updated_at FROM issue_observations WHERE repo=?1 AND task=?2 ORDER BY number")
      .unwrap();
    stmt
      .query_map(rusqlite::params![ALPHA, self.task.as_str()], |row| {
        Ok(IssueSnapshot {
          number: issue(u64::try_from(row.get::<_, i64>(0)?).unwrap()),
          closed: row.get(1)?,
          updated_at: TimestampSecs::new(u64::try_from(row.get::<_, i64>(2)?).unwrap()),
          blocked_by: vec![],
          parent: None,
          is_bug: false,
          excluded_by_label: false,
        })
      })
      .unwrap()
      .collect::<Result<Vec<_>, _>>()
      .unwrap()
  }

  fn report(&mut self, valid: bool) {
    let closed = self.stored_issues().iter().filter(|i| i.closed).map(|i| i.number).collect();
    let epoch = if valid { self.epoch } else { self.epoch + 1 };
    let result = self.r.world.control(ControlInput::Report(ReportControl::ReportComplete {
      repo: repo(ALPHA),
      task: self.task.clone(),
      epoch,
      closed_issues: closed,
    }));
    if !valid {
      assert!(matches!(result.replies.as_slice(), [ControlReply::Rejected(_)]));
    }
  }

  fn merge(&mut self) {
    let issues = self.stored_issues();
    let w = &mut self.r.world;
    w.github.put_repo(RepoSnapshot {
      repo: repo(ALPHA),
      fetch_started_at: TimestampSecs::new(w.now),
      issues,
      pull_requests: vec![],
    });
    queue_event(w, 91, ObservedGitHubState::Merged);
  }

  fn act(&mut self, op: &str) {
    let (verb, arg) = op.split_once(':').unwrap_or((op, ""));
    match verb {
      | "receive" => self.receive(job(arg)),
      | "fetch" => self.fetch(job(arg)),
      | "restart" => {
        self.held.clear();
        self.r.restart();
      },
      | "report" => self.report(true),
      | "epoch" => self.report(false),
      | "merge" => self.merge(),
      | "grace" => {
        self.r.world.advance(121);
        self.r.world.timer(TimerInput::IssueCloseSweep);
      },
      | mode => self.response(job(arg), mode),
    }
  }
}

fn run_trace(name: &str, operations: &str) {
  let path = Path::new(env!("CARGO_MANIFEST_DIR"))
    .join("tests/fixtures/issue43_itf/observation")
    .join(format!("{name}.itf.json"));
  let itf: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
  let trace = itf["states"].as_array().unwrap();
  let mut f = Fixture::new(&trace[0]);
  if name == "recoveryTest" {
    let r = &mut f.r;
    r.world
      .raw()
      .execute(
        "INSERT INTO issue_observations VALUES(?1,12,?2,0,?3,?3)",
        rusqlite::params![ALPHA, f.task.as_str(), i64::try_from(r.base).unwrap()],
      )
      .unwrap();
    r.restart();
    let stored_owner: Option<String> = r
      .world
      .raw()
      .query_row("SELECT task FROM issue_observations WHERE repo=?1 AND number=12", [ALPHA], |row| row.get(0))
      .unwrap();
    assert_eq!(stored_owner.as_deref(), Some(f.task.as_str()), "recoveryTest initial #12 must preserve task owner");
  }
  assert!(f.matches(&trace[0]), "{name} initial state");
  let ops: Vec<_> = operations.split_whitespace().collect();
  assert_eq!(ops.len() + 1, trace.len(), "{name}");
  for (i, op) in ops.into_iter().enumerate() {
    f.act(op);
    let match_expected = !((name.starts_with("mutants/")) && i + 2 == trace.len());
    let expected = if trace[i + 1].get("t").is_some() { &trace[i + 1] } else { &trace[i] };
    let match_expected = match_expected && !(name == "mutants/staleStep" && i >= 3);
    if name == "mutants/staleStep" && i >= 3 {
      // この列は大きい取得元世代4の受理が世代3の前。Shellは受理順で先行応答を棄却する。
      let pending: i64 = f.r.world.raw().query_row("SELECT count(*) FROM webhook_refetch", [], |r| r.get(0)).unwrap();
      assert_eq!(pending, 2);
      let observed = f.stored_issues();
      if i == 5 {
        assert!(observed.iter().any(|x| x.number == issue(12) && !x.closed && x.updated_at.get() == f.r.base + 3));
      } else {
        assert!(observed.is_empty());
      }
    }

    assert_eq!(f.matches(expected), match_expected, "{name} step {} {op}", i + 1);
    if name == "mutants/sweepStep" && i + 2 == trace.len() {
      let db = f.r.world.raw();
      let pending: Vec<String> = db
        .prepare("SELECT delivery_id FROM webhook_refetch ORDER BY delivery_id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
      assert_eq!(
        pending,
        vec![format!("{ALPHA}:{:016x}", job("FirstB").id)],
        "FirstB stays pending and Foreign completes"
      );
      let beta_closed: bool = db
        .query_row("SELECT closed FROM issue_observations WHERE repo=?1 AND number=11", [BETA], |row| row.get(0))
        .unwrap();
      assert!(beta_closed, "acme/beta#11 closed observation must be persisted");
    }
  }
  if name == "mutants/staleStep" {
    let at = f.r.base;
    for (stamp, closed, expected) in [(3, false, vec![5, 8]), (4, true, vec![8])] {
      f.r.restart();
      assert!(f.r.requests.contains_key(&5));
      issue_response(&mut f.r, 5, &[(12, closed, at + stamp)]);
      f.r.restart();
      assert_eq!(f.r.requests.keys().copied().collect::<Vec<_>>(), expected);
      assert!(
        f.stored_issues()
          .iter()
          .any(|x| x.number == issue(12) && x.updated_at.get() == at + stamp && x.closed == closed)
      );
    }
  }
}

#[test]
fn observation_itf_single_mixed_and_tokens() {
  run_trace("singleTest", "receive:SingleA fetch:SingleA accept:SingleA report");
  run_trace(
    "mixedTest",
    "receive:BaselineB fetch:BaselineB accept:BaselineB receive:FirstB fetch:FirstB receive:Mixed fetch:Mixed wrongKey:Mixed wrongGen:Mixed accept:Mixed accept:FirstB receive:LastB fetch:LastB accept:LastB",
  );
}

#[test]
fn observation_itf_stale_metadata_and_recovery() {
  run_trace(
    "staleBeforeApplyTest",
    "receive:FirstB fetch:FirstB receive:Mixed accept:FirstB restart receive:Mixed fetch:Mixed accept:Mixed fetch:FirstB accept:FirstB",
  );
  run_trace("metadataTest", "receive:SingleA fetch:SingleA empty:SingleA");
  run_trace(
    "recoveryTest",
    "receive:Mixed fetch:Mixed partial:Mixed fetch:Mixed staleB:Mixed fetch:Mixed fail:Mixed restart receive:Mixed fetch:Mixed accept:Mixed restart receive:Mixed",
  );
}

#[test]
fn observation_itf_distinct_owners_and_repositories() {
  run_trace(
    "blockedTargetTest",
    "receive:Unavailable fetch:Unavailable accept:Unavailable fetch:Unavailable receive:Foreign fetch:Foreign accept:Foreign receive:SingleA fetch:SingleA accept:SingleA",
  );
  run_trace(
    "crossTaskTest",
    "receive:FirstB fetch:FirstB receive:CrossTask fetch:CrossTask partial:CrossTask restart fetch:FirstB accept:FirstB fetch:CrossTask accept:CrossTask",
  );
}

#[test]
fn observation_itf_closure_verification_and_epoch() {
  run_trace("waitTest", "report receive:Mixed fetch:Mixed accept:Mixed receive:LastB fetch:LastB accept:LastB");
  run_trace("epochTest", "epoch");
  // 現行の完了報告は repo・task・epoch までを受け取り、送信者を表す欄を持たない。
  // workerTest の別担当・同epochは表現不能で未照合。
  run_trace("sc042Test", "receive:Mixed fetch:Mixed accept:Mixed receive:LastB fetch:LastB accept:LastB merge");
  run_trace("sc043Test", "receive:Mixed fetch:Mixed accept:Mixed merge grace receive:LastB fetch:LastB accept:LastB");
}

#[test]
fn observation_itf_mutants() {
  run_trace("mutants/noEvidenceStep", "receive:Mixed fetch:Mixed partial:Mixed");
  run_trace("mutants/partialStep", "receive:Mixed fetch:Mixed partial:Mixed");
  run_trace("mutants/releaseStep", "receive:SingleA fetch:SingleA accept:SingleA");
  run_trace(
    "mutants/staleStep",
    "receive:LastB fetch:LastB receive:CrossTask accept:LastB fetch:CrossTask accept:CrossTask",
  );
  run_trace("mutants/sweepStep", "receive:FirstB receive:Foreign fetch:Foreign accept:Foreign");
  run_trace("mutants/sweepMixedTest", "receive:FirstB fetch:FirstB receive:Mixed fetch:Mixed accept:Mixed");
  run_trace(
    "mutants/overwriteReopenTest",
    "receive:BaselineB fetch:BaselineB accept:BaselineB receive:FirstB fetch:FirstB receive:Mixed fetch:Mixed accept:Mixed accept:FirstB",
  );
}
