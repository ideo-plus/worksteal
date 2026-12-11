//! クラッシュ再起動の性質試験（R1〜R8）。4 つのクラッシュ点で核を捨て、同じ SQLite から復元して続ける。
//!
//! 外部の世界（フェイク）はクラッシュしない。再起動は `SqliteStore::open` → `load` → `CoreGateway::hydrate` →
//! `load_shell` → `RuntimeCore::new` → `Restarted`。

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use proptest::prelude::*;
use proptest::test_runner::Config as ProptestConfig;
use tempfile::TempDir;
use worksteal_domain::{
  DomainError, FencingEpoch, GlobalHostBudget, IssueNumber, OrcaWorkerStatus, Permille, PriorityTier, RepoPool,
  SchedulerState, TimestampSecs, WorktreeState,
};
use worksteal_runtime::{
  CommitBatch, CommitReceipt, CommitSink, ControlInput, ControlReply, CoreGateway, EnvSnapshot, FakeGitHub,
  FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, GatewayError, HeartbeatInput, HostBudgetSample,
  IdempotencyKey, KeyInternTable, OrcaCall, OrcaStatusSample, PortBundle, PortRequest, PreparedStep, RepoId,
  ReportControl, RuntimeCore, RuntimeEnvelope, RuntimeInput, SqliteStore, StoreError, SyncDriver, TaskControl,
  TaskUlid, TimerInput, ValidatedConfig, WorktreeActivity, WorktreeInspection, WorktreePath, deliver,
};

const REPO: &str = "acme/alpha";
const SECRET_ENV: &str = "WORKSTEAL_WEBHOOK_SECRET";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrashPoint {
  /// `persist` が失敗し `fatal` になる。
  BeforeCommit,
  /// `persist` は DB へ書き終えたが、メモリを差し替える前に落ちる（DB がメモリより 1 確定だけ進む）。
  AfterCommitBeforeSwap,
  /// `InFlight` を書いた配送要求をフェイクへ渡さずに核を捨てる。
  AfterInFlightBeforeDelivery,
  /// フェイクで配送を実行し、結果を核へ返さずに核を捨てる。
  AfterDeliveryBeforeRecord,
}

#[derive(Debug, Clone)]
enum Op {
  Enqueue,
  Schedule,
  Complete(usize),
  Fail(usize),
  Advance(u64),
  Due,
  Crash(CrashPoint),
}

/// 確定を指定のクラッシュ点で止める書き込み口。試験は `armed`・`crashed`・`committed` を共有して外から仕掛ける。
struct CrashingSink {
  inner: SqliteStore,
  armed: Rc<Cell<Option<CrashPoint>>>,
  crashed: Rc<Cell<bool>>,
  committed: Rc<RefCell<Option<Committed>>>,
}

/// `AfterCommitBeforeSwap` で DB にだけ書かれたステップ（R3 の照合に使う）。
#[derive(Debug, Clone)]
struct Committed {
  pools: Vec<RepoPool>,
  removed: usize,
  next_epoch: u64,
}

impl CommitSink for CrashingSink {
  const EMITS_REQUESTS: bool = true;

  fn persist(&mut self, step: PreparedStep, batch: &CommitBatch) -> Result<CommitReceipt, StoreError> {
    match self.armed.take() {
      | Some(CrashPoint::BeforeCommit) => {
        self.crashed.set(true);
        Err(StoreError::Io(std::io::Error::other("crash before commit")))
      },
      | Some(CrashPoint::AfterCommitBeforeSwap) => {
        self.crashed.set(true);
        let committed = Committed {
          pools: step.pools().to_vec(),
          removed: step.removed().len(),
          next_epoch: step.next_epoch().get(),
        };
        drop(self.inner.persist(step, batch)?);
        self.committed.replace(Some(committed));
        Err(StoreError::Io(std::io::Error::other("crash after commit, before swap")))
      },
      | other => {
        self.armed.set(other);
        self.inner.persist(step, batch)
      },
    }
  }

  fn persist_side(&mut self, batch: &CommitBatch, at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError> {
    self.inner.persist_side(batch, at)
  }
}

type State = (SchedulerState, KeyInternTable, u64);

struct Harness {
  dir: TempDir,
  config: ValidatedConfig,
  core: Option<RuntimeCore<CrashingSink>>,
  github: FakeGitHub,
  orca: FakeOrca,
  git: FakeGitWorktree,
  host: FakeHostBudget,
  notifier: FakeNotifier,
  now: u64,
  next_issue: u64,
  max_committed_epoch: u64,
  crash_points: BTreeSet<&'static str>,
  armed: Rc<Cell<Option<CrashPoint>>>,
  crashed: Rc<Cell<bool>>,
  committed: Rc<RefCell<Option<Committed>>>,
}

fn budget() -> GlobalHostBudget {
  GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(100).expect("permille"),
    max_kern_num_files_permille: Permille::new(900).expect("permille"),
    active_lean_builds: 0,
    max_lean_builds: 1,
    active_apalache_runs: 0,
    max_apalache_runs: 1,
  }
}

fn repo() -> RepoId {
  RepoId::parse(REPO).expect("repo")
}

fn config_yaml(db: &Path) -> String {
  format!(
    "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\nstorage:\n  sqlite_path: {}\nwebhook:\n  secret_env: {SECRET_ENV}\n\
     repositories:\n  - repo: {REPO}\n    orca_repo_id: 00000000-0000-4000-8000-000000000000\n    local_clone_path: /srv/r\n    \
     lieutenant_bot: lieutenant\n    max_workers: 2\n    allowed_agents: [antigravity]\n    allowed_models: [gemini-4-neon-medium]\n",
    db.display()
  )
}

fn state_of(core: &RuntimeCore<CrashingSink>) -> State {
  let view = core.view();
  (view.scheduler().clone(), view.interns().clone(), view.commit_seq())
}

impl Harness {
  fn new() -> Self {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("worksteal.db");
    let env = EnvSnapshot::from_names([SECRET_ENV]);
    let config = ValidatedConfig::from_yaml(config_yaml(&db).as_bytes(), &env).expect("config");
    let root = WorktreePath::parse(&dir.path().join("worktrees")).expect("root");
    let sample = HostBudgetSample {
      kern_num_files_ratio: Permille::new(100).expect("permille"),
      active_lean_builds: 0,
      active_apalache_runs: 0,
    };
    let mut harness = Self {
      dir,
      config,
      core: None,
      github: FakeGitHub::new(),
      orca: FakeOrca::new(),
      git: FakeGitWorktree::new(root),
      host: FakeHostBudget::new(sample),
      notifier: FakeNotifier::new(),
      now: 1_000_000,
      next_issue: 1,
      max_committed_epoch: 1,
      crash_points: BTreeSet::new(),
      armed: Rc::new(Cell::new(None)),
      crashed: Rc::new(Cell::new(false)),
      committed: Rc::new(RefCell::new(None)),
    };
    for n in 1..=400 {
      let path = WorktreePath::parse(&harness.dir.path().join("worktrees").join(format!("child-{n}"))).expect("path");
      let inspection = WorktreeInspection {
        state: WorktreeState::NoPrClean,
        unpushed_safe: true,
        inspected_at: TimestampSecs::new(0),
      };
      harness.git.set_inspection(path, inspection);
    }
    harness.restart();
    harness
  }

  fn db(&self) -> PathBuf {
    self.dir.path().join("worksteal.db")
  }

  fn core(&self) -> &RuntimeCore<CrashingSink> {
    self.core.as_ref().expect("core")
  }

  /// R1・R3・R7：同じ DB から復元する。復元した状態は捨てる直前の核の状態（＝最後に確定した状態）と等しい。
  fn restart(&mut self) {
    let before = self.core.take().map(|core| state_of(&core));
    let store = SqliteStore::open(&self.db(), 5_000).expect("reopen");
    let gateway = CoreGateway::hydrate(store.load().expect("load"), budget());
    let gateway = gateway.expect("R7: hydrate never fails after a crash");
    let shell = store.load_shell().expect("shell records");
    self.armed.set(None);
    self.crashed.set(false);
    let sink = CrashingSink {
      inner: store,
      armed: Rc::clone(&self.armed),
      crashed: Rc::clone(&self.crashed),
      committed: Rc::clone(&self.committed),
    };
    let core = RuntimeCore::new(gateway, sink, self.config.clone(), shell);
    match (before, self.committed.take()) {
      | (Some(before), None) => {
        assert_eq!(state_of(&core), before, "R3: restored state equals the last committed state")
      },
      | (Some(before), Some(committed)) => {
        let restored = state_of(&core);
        assert_eq!(restored.2, before.2 + 1, "R3: the commit that reached the DB before the swap is restored");
        assert_eq!(restored.0.next_epoch.get(), committed.next_epoch);
        assert_eq!(committed.removed, 0);
        for pool in &committed.pools {
          assert!(restored.0.pools.contains(pool), "R3: the committed pool is restored as written");
        }
        self.max_committed_epoch = self.max_committed_epoch.max(committed.next_epoch);
      },
      | (None, _) => {},
    }
    let restored_epoch = core.view().scheduler().next_epoch.get();
    assert!(restored_epoch >= self.max_committed_epoch, "R1: next_epoch regressed to {restored_epoch}");
    self.core = Some(core);
    self.run(RuntimeInput::Restarted, None);
    self.check_stale_reports_rejected();
  }

  /// 入力を処理し、要求を実行して戻す。`crash` の点に来たら核を捨てて再起動する。
  fn run(&mut self, input: RuntimeInput, crash: Option<CrashPoint>) -> Vec<ControlReply> {
    if let Some(point @ (CrashPoint::BeforeCommit | CrashPoint::AfterCommitBeforeSwap)) = crash {
      self.armed.set(Some(point));
    }
    let mut queue = vec![input];
    let mut replies = Vec::new();
    while let Some(input) = queue.pop() {
      let out = self.core.as_mut().expect("core").handle(RuntimeEnvelope { now: TimestampSecs::new(self.now), input });
      replies.extend(out.replies);
      self.note_committed();
      if out.fatal.is_some() || self.crashed.get() {
        return self.crash(crash, replies);
      }
      for request in out.requests {
        if let Some(input) = self.execute(request, crash) {
          queue.insert(0, input);
        } else {
          return self.crash(crash, replies);
        }
      }
    }
    if crash.is_some() {
      return self.crash(crash, replies);
    }
    replies
  }

  /// 要求を実行する。配送のクラッシュ点では `None`（核を捨てる）。
  fn execute(&mut self, request: PortRequest, crash: Option<CrashPoint>) -> Option<RuntimeInput> {
    let mut ports = PortBundle {
      github: &mut self.github,
      orca: &mut self.orca,
      git: &mut self.git,
      host: &mut self.host,
      notifier: &mut self.notifier,
    };
    if let PortRequest::Deliver { payload, .. } = &request {
      match crash {
        | Some(CrashPoint::AfterInFlightBeforeDelivery) => return None,
        | Some(CrashPoint::AfterDeliveryBeforeRecord) => {
          let _ = deliver(&mut ports, payload);
          return None;
        },
        | _ => {},
      }
    }
    let driver = SyncDriver::new(self.dir.path().join("unused.yaml"), EnvSnapshot::default());
    Some(driver.execute(&mut ports, request, TimestampSecs::new(self.now)))
  }

  fn crash(&mut self, crash: Option<CrashPoint>, replies: Vec<ControlReply>) -> Vec<ControlReply> {
    if let Some(point) = crash {
      self.crash_points.insert(match point {
        | CrashPoint::BeforeCommit => "BeforeCommit",
        | CrashPoint::AfterCommitBeforeSwap => "AfterCommitBeforeSwap",
        | CrashPoint::AfterInFlightBeforeDelivery => "AfterInFlightBeforeDelivery",
        | CrashPoint::AfterDeliveryBeforeRecord => "AfterDeliveryBeforeRecord",
      });
    }
    self.restart();
    replies
  }

  fn note_committed(&mut self) {
    let epoch = self.core().view().scheduler().next_epoch.get();
    self.max_committed_epoch = self.max_committed_epoch.max(epoch);
  }

  fn apply(&mut self, op: &Op) {
    match op {
      | Op::Enqueue => {
        self.run(enqueue(self.next_issue), None);
        self.next_issue += 1;
      },
      | Op::Schedule => {
        self.run(RuntimeInput::Timer(TimerInput::ScheduleRound), None);
      },
      | Op::Complete(pick) => {
        if let Some((task, epoch)) = self.leased(*pick) {
          let report =
            ReportControl::ReportComplete { repo: repo(), task, epoch: epoch.get(), closed_issues: Vec::new() };
          self.run(RuntimeInput::Control(ControlInput::Report(report)), None);
        }
      },
      | Op::Fail(pick) => self.fail_worker(*pick),
      | Op::Advance(secs) => {
        self.now += secs;
        self.run(RuntimeInput::Timer(TimerInput::CooldownSweep), None);
      },
      | Op::Due => {
        self.run(RuntimeInput::Timer(TimerInput::OutboxDue), None);
      },
      | Op::Crash(point) => self.crash_at(*point),
    }
  }

  fn crash_at(&mut self, point: CrashPoint) {
    match point {
      | CrashPoint::BeforeCommit => {
        self.run(enqueue(self.next_issue), Some(point));
        self.next_issue += 1;
      },
      | CrashPoint::AfterCommitBeforeSwap => {
        self.run(enqueue(self.next_issue), None);
        self.next_issue += 1;
        self.run(RuntimeInput::Timer(TimerInput::ScheduleRound), Some(point));
      },
      | CrashPoint::AfterInFlightBeforeDelivery | CrashPoint::AfterDeliveryBeforeRecord => {
        self.run(enqueue(self.next_issue), None);
        self.next_issue += 1;
        self.run(RuntimeInput::Timer(TimerInput::ScheduleRound), Some(point));
      },
    }
  }

  fn leased(&self, pick: usize) -> Option<(TaskUlid, FencingEpoch)> {
    let leased: Vec<_> = self
      .core()
      .view()
      .scheduler()
      .pools
      .iter()
      .flat_map(|pool| pool.tasks.iter())
      .filter_map(|task| task.active_lease.map(|lease| (TaskUlid::from_key(task.key), lease.epoch)))
      .collect();
    (!leased.is_empty()).then(|| leased[pick % leased.len()].clone())
  }

  fn fail_worker(&mut self, pick: usize) {
    let Some((task, _)) = self.leased(pick) else { return };
    let view = self.core().view();
    let lease = view
      .scheduler()
      .pools
      .iter()
      .flat_map(|pool| pool.tasks.iter())
      .find(|t| t.key == task.to_key())
      .and_then(|t| t.active_lease)
      .expect("leased");
    let worker = view.interns().worker_id(lease.worker_key).expect("worker").clone();
    let input = RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo: repo(),
      worker: worker.clone(),
      status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
      activity: WorktreeActivity::default(),
    });
    self.run(input, None);
    let recover = worksteal_runtime::PoolControl::RecoverWorker { repo: repo(), worker };
    self.run(RuntimeInput::Control(ControlInput::Pool(recover)), None);
  }

  /// R8：再起動の前に失効した世代の完了報告は、再起動の後も `StaleEpoch` で拒否される。
  fn check_stale_reports_rejected(&mut self) {
    let active: Vec<(TaskUlid, u64)> = self
      .core()
      .view()
      .scheduler()
      .pools
      .iter()
      .flat_map(|pool| pool.tasks.iter())
      .filter_map(|t| t.active_lease.map(|lease| (TaskUlid::from_key(t.key), lease.epoch.get())))
      .collect();
    let stale: Vec<(TaskUlid, u64)> =
      launches(&self.db()).into_iter().filter(|launch| !active.contains(launch)).take(3).collect();
    for (task, epoch) in stale {
      let report = ReportControl::ReportComplete { repo: repo(), task, epoch, closed_issues: Vec::new() };
      let replies = self.run(RuntimeInput::Control(ControlInput::Report(report)), None);
      assert_eq!(
        replies,
        vec![ControlReply::Rejected(GatewayError::Rejected(DomainError::StaleEpoch))],
        "R8: a stale epoch {epoch} is rejected after the restart"
      );
    }
  }

  /// 最後にクラッシュなしで配送を流し切ってから、R2・R4・R5・R6 を確かめる。
  fn finish(mut self) -> (BTreeSet<&'static str>, usize) {
    for _ in 0..12 {
      self.now += 300;
      self.run(RuntimeInput::Timer(TimerInput::OutboxDue), None);
    }
    let rows = outbox(&self.db());
    assert!(rows.iter().all(|r| !matches!(r.status.as_str(), "pending" | "in_flight" | "failed_retry")), "{rows:?}");

    let mut previous = 0;
    let mut seen = BTreeSet::new();
    for row in rows.iter().filter(|r| r.effect_type == "SpawnWorker" || r.effect_type == "ResumeWorker") {
      let epoch = row.epoch.expect("launch epoch");
      assert!(epoch > previous, "R2: launch epochs are issued in increasing order");
      assert!(seen.insert((row.task.clone(), epoch)), "R2: (task, epoch) is never reissued");
      previous = epoch;
    }

    let started: BTreeSet<String> = self
      .orca
      .calls()
      .iter()
      .filter_map(|call| match call {
        | OrcaCall::Start(launch) => Some(launch.idempotency_key.as_str().to_string()),
        | _ => None,
      })
      .collect();
    for row in &rows {
      let key = IdempotencyKey::parse(&row.key).expect("key");
      let is_launch = row.effect_type == "SpawnWorker" || row.effect_type == "ResumeWorker";
      if row.status == "delivered" && is_launch {
        assert!(self.orca.dispatch_for(&key).is_some(), "R4: delivered launch {} started a worker", row.key);
      }
      if row.status == "superseded" && row.attempt == 0 {
        assert!(!started.contains(&row.key), "R6: never-dispatched superseded launch {} reached Orca", row.key);
      }
      assert_ne!(row.status, "dead_letter", "no failure was injected, so nothing is abandoned");
    }
    let launch_rows: Vec<&Row> =
      rows.iter().filter(|r| r.effect_type == "SpawnWorker" || r.effect_type == "ResumeWorker").collect();
    let delivered: BTreeSet<String> =
      launch_rows.iter().filter(|r| r.status == "delivered").map(|r| r.key.clone()).collect();
    let dispatched: BTreeSet<String> = launch_rows.iter().filter(|r| r.attempt >= 1).map(|r| r.key.clone()).collect();
    let issued: BTreeSet<String> = started
      .iter()
      .filter(|key| self.orca.dispatch_for(&IdempotencyKey::parse(key).expect("key")).is_some())
      .cloned()
      .collect();
    assert!(delivered.is_subset(&issued), "R5: every delivered launch started exactly one worker");
    assert!(issued.is_subset(&dispatched), "R5: Orca started only launches the core put in flight");
    assert_eq!(self.orca.distinct_starts(), issued.len(), "R5: one worker per launch key");
    for key in issued.difference(&delivered) {
      let status = &launch_rows.iter().find(|r| &r.key == key).expect("row").status;
      assert_eq!(status, "superseded", "R5: a started but unrecorded launch {key} can only end superseded");
    }
    let delivered_notices =
      rows.iter().filter(|r| r.effect_type == "NotifyLieutenant" && r.status == "delivered").count();
    assert_eq!(self.notifier.distinct_keys(), delivered_notices, "R5: one notice per notice key");
    let notice_keys: BTreeSet<&str> = self.notifier.delivered().iter().map(|m| m.idempotency_key.as_str()).collect();
    for row in rows.iter().filter(|r| r.effect_type == "NotifyLieutenant" && r.status == "delivered") {
      assert!(notice_keys.contains(row.key.as_str()), "R4: delivered notice {} reached the notifier", row.key);
    }
    let handovers = rows.iter().filter(|r| r.key.starts_with("handover:")).count();
    (std::mem::take(&mut self.crash_points), handovers)
  }
}

fn enqueue(n: u64) -> RuntimeInput {
  RuntimeInput::Control(ControlInput::Task(TaskControl::Enqueue {
    repo: repo(),
    linked_issues: vec![IssueNumber::new(n).expect("issue")],
    parent_issue: None,
    blocked_by_issues: Vec::new(),
    priority: PriorityTier::Normal,
  }))
}

#[derive(Debug)]
struct Row {
  key: String,
  effect_type: String,
  task: Option<String>,
  epoch: Option<u64>,
  status: String,
  attempt: i64,
}

fn outbox(db: &Path) -> Vec<Row> {
  let connection = rusqlite::Connection::open(db).expect("raw");
  let mut statement = connection
    .prepare(
      "SELECT idempotency_key, effect_type, task_key, epoch, status, attempt FROM outbox_entries
         ORDER BY commit_seq, effect_index",
    )
    .expect("query");
  statement
    .query_map([], |row| {
      Ok(Row {
        key: row.get(0)?,
        effect_type: row.get(1)?,
        task: row.get(2)?,
        epoch: row.get::<_, Option<i64>>(3)?.map(|e| e as u64),
        status: row.get(4)?,
        attempt: row.get(5)?,
      })
    })
    .expect("rows")
    .collect::<Result<_, _>>()
    .expect("collect")
}

fn launches(db: &Path) -> Vec<(TaskUlid, u64)> {
  outbox(db)
    .into_iter()
    .filter(|r| r.effect_type == "SpawnWorker" || r.effect_type == "ResumeWorker")
    .filter_map(|r| Some((TaskUlid::parse(r.task.as_deref()?).ok()?, r.epoch?)))
    .collect()
}

fn crash_point() -> impl Strategy<Value = CrashPoint> {
  prop_oneof![
    Just(CrashPoint::BeforeCommit),
    Just(CrashPoint::AfterCommitBeforeSwap),
    Just(CrashPoint::AfterInFlightBeforeDelivery),
    Just(CrashPoint::AfterDeliveryBeforeRecord),
  ]
}

fn op() -> impl Strategy<Value = Op> {
  prop_oneof![
    3 => Just(Op::Enqueue),
    3 => Just(Op::Schedule),
    2 => (0_usize..4).prop_map(Op::Complete),
    2 => (0_usize..4).prop_map(Op::Fail),
    2 => (1_u64..400).prop_map(Op::Advance),
    1 => Just(Op::Due),
    3 => crash_point().prop_map(Op::Crash),
  ]
}

fn run_ops(ops: &[Op]) -> (BTreeSet<&'static str>, usize) {
  let mut harness = Harness::new();
  for op in ops {
    harness.apply(op);
  }
  harness.finish()
}

proptest! {
  #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

  #[test]
  fn crash_restart_preserves_r1_through_r8(ops in proptest::collection::vec(op(), 1..60)) {
    run_ops(&ops);
  }
}

/// 4 つのクラッシュ点すべてで実際に核を捨てて復元したこと（性質が空振りしていないこと）を確かめる。
#[test]
fn every_crash_point_is_exercised_with_work_in_flight() {
  let points = [
    CrashPoint::BeforeCommit,
    CrashPoint::AfterCommitBeforeSwap,
    CrashPoint::AfterInFlightBeforeDelivery,
    CrashPoint::AfterDeliveryBeforeRecord,
  ];
  let mut ops = vec![Op::Enqueue, Op::Schedule];
  for point in points {
    ops.extend([Op::Crash(point), Op::Enqueue, Op::Schedule, Op::Fail(0), Op::Advance(399), Op::Due, Op::Complete(0)]);
  }
  let (exercised, handovers) = run_ops(&ops);
  assert_eq!(exercised.len(), 4, "{exercised:?}");
  assert!(handovers > 0, "a reassignment with Q13 rows happened between crashes");
}
