//! クラッシュ再起動の性質試験（R1〜R8）。5 つのクラッシュ点で核を捨て、同じ SQLite から復元して続ける。
//!
//! 外部の世界（フェイク）はクラッシュしない。再起動は `SqliteStore::open` → `load` → `CoreGateway::hydrate` →
//! `load_shell` → `RuntimeCore::new` → `Restarted`。
//!
//! R5・R6 の除外集合：`AfterDeliveryBeforeRecord` で Orca が実際に起動した後に応答を失い、その後に `Superseded` で
//! 終わった起動命令（`lost_delivery_then_superseded`）だけ。核は起動を知らないまま世代を失うので、Orca には
//! 起動したワーカーが残りうる。この集合には補償の性質（`LaunchSupersededAfterAttempt` の監査行が残る、または
//! 起動したワーカーへ中断が届く）を別に確かめる。

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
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
  IdempotencyKey, KeyInternTable, OrcaCall, OrcaStatusSample, OutboxPayload, PortBundle, PortRequest, PreparedStep,
  RepoId, ReportControl, RuntimeCore, RuntimeEnvelope, RuntimeInput, SqliteStore, StoreError, SyncDriver, TaskControl,
  TaskUlid, TimerInput, ValidatedConfig, WorktreeActivity, WorktreeInspection, WorktreePath,
};
use worksteal_runtime::{ConfigInput, IssueSnapshot, ObservationInput, PortError, PortErrorKind, RepoSnapshot};
use worksteal_runtime::{WebhookDelivery, WebhookEvent};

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
  /// フェイクで配送を実行し、結果を核へ返さずに核を捨てる。`fail_redelivery` なら、Orca が起動したのに応答を失った
  /// 起動命令に限り、再起動直後の再配送を失敗させる（通知など別の行が落ちたときは失敗を積まない）。
  AfterDeliveryBeforeRecord { fail_redelivery: bool },
  /// Shell だけの小さなトランザクション（`InFlight` の先書き・監査行）が失敗し `fatal` になる。
  PersistSide,
}

impl CrashPoint {
  const fn name(self) -> &'static str {
    match self {
      | Self::BeforeCommit => "BeforeCommit",
      | Self::AfterCommitBeforeSwap => "AfterCommitBeforeSwap",
      | Self::AfterInFlightBeforeDelivery => "AfterInFlightBeforeDelivery",
      | Self::AfterDeliveryBeforeRecord { .. } => "AfterDeliveryBeforeRecord",
      | Self::PersistSide => "PersistSide",
    }
  }
}

#[derive(Debug, Clone)]
enum Op {
  Enqueue,
  Schedule,
  Complete(usize),
  Fail(usize),
  Advance(u64),
  Due,
  Observe(usize),
  Reload,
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

  fn prune(&mut self, webhook_before: TimestampSecs, audit_before: TimestampSecs) -> Result<(), StoreError> {
    self.inner.prune(webhook_before, audit_before).map(|_| ())
  }

  fn latest_owner(
    &self,
    repo: &worksteal_runtime::RepoId,
    task: &worksteal_runtime::TaskUlid,
  ) -> Result<Option<worksteal_runtime::DispatchRecord>, StoreError> {
    self.inner.latest_owner(repo, task)
  }

  fn launch_confirmed(
    &self,
    repo: &worksteal_runtime::RepoId,
    task: &worksteal_runtime::TaskUlid,
    epoch: worksteal_domain::FencingEpoch,
  ) -> Result<bool, StoreError> {
    self.inner.launch_confirmed(repo, task, epoch)
  }

  fn interrupt_state(
    &self,
    key: &worksteal_runtime::IdempotencyKey,
  ) -> Result<worksteal_runtime::InterruptState, worksteal_runtime::StoreError> {
    self.inner.interrupt_state(key)
  }

  fn dead_letter_interrupt(
    &self,
    key: &worksteal_runtime::IdempotencyKey,
  ) -> Result<Option<worksteal_runtime::OutboxRecord>, worksteal_runtime::StoreError> {
    self.inner.dead_letter_interrupt(key)
  }

  fn outbox_counts(&self) -> Result<Vec<(String, u64)>, StoreError> {
    self.inner.outbox_counts()
  }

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
    match self.armed.take() {
      | Some(CrashPoint::PersistSide) => {
        self.crashed.set(true);
        Err(StoreError::Io(std::io::Error::other("crash in a side transaction")))
      },
      | other => {
        self.armed.set(other);
        self.inner.persist_side(batch, at)
      },
    }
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
  closed_issues: BTreeSet<u64>,
  next_delivery: u64,
  max_workers: u16,
  max_committed_epoch: u64,
  crash_points: BTreeSet<&'static str>,
  /// `AfterDeliveryBeforeRecord` で Orca が起動したのに核へ結果が戻らなかった起動命令のキー。
  lost_deliveries: BTreeSet<String>,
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

fn config_yaml(db: &Path, max_workers: u16) -> String {
  format!(
    "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\nstorage:\n  sqlite_path: {}\nwebhook:\n  secret_env: {SECRET_ENV}\n\
     repositories:\n  - repo: {REPO}\n    orca_repo_id: 00000000-0000-4000-8000-000000000000\n    local_clone_path: /srv/r\n    \
     lieutenant_bot: lieutenant\n    max_workers: {max_workers}\n    allowed_agents: [antigravity]\n    allowed_models: [gemini-4-neon-medium]\n",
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
    let config_path = dir.path().join("worksteal.yaml");
    std::fs::write(&config_path, config_yaml(&db, 2)).expect("write config");
    let config = ValidatedConfig::from_yaml(config_yaml(&db, 2).as_bytes(), &env()).expect("config");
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
      closed_issues: BTreeSet::new(),
      next_delivery: 1,
      max_workers: 2,
      max_committed_epoch: 1,
      crash_points: BTreeSet::new(),
      lost_deliveries: BTreeSet::new(),
      armed: Rc::new(Cell::new(None)),
      crashed: Rc::new(Cell::new(false)),
      committed: Rc::new(RefCell::new(None)),
    };
    harness.restart();
    harness
  }

  fn db(&self) -> PathBuf {
    self.dir.path().join("worksteal.db")
  }

  fn config_path(&self) -> PathBuf {
    self.dir.path().join("worksteal.yaml")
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
    let yaml = std::fs::read(self.config_path()).expect("read config");
    self.config = ValidatedConfig::from_yaml(&yaml, &env()).expect("config");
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
    if let Some(point @ (CrashPoint::BeforeCommit | CrashPoint::AfterCommitBeforeSwap | CrashPoint::PersistSide)) =
      crash
    {
      self.armed.set(Some(point));
    }
    let mut queue = vec![input];
    let mut replies = Vec::new();
    while let Some(input) = queue.pop() {
      let out = self.core.as_mut().expect("core").handle(RuntimeEnvelope { now: TimestampSecs::new(self.now), input });
      replies.extend(out.replies);
      self.note_committed();
      if self.crashed.get() {
        return self.crash(crash, replies);
      }
      assert!(out.fatal.is_none(), "fatal without an injected crash: {:?}", out.fatal);
      for request in out.requests {
        if let Some(input) = self.execute(request, crash) {
          queue.insert(0, input);
        } else {
          return self.crash(crash, replies);
        }
      }
    }
    if crash.is_some() {
      self.restart();
    }
    replies
  }

  /// 要求を実行する。配送のクラッシュ点では `None`（核を捨てる）。作業ツリー検査は実物と同じく検査した時刻を付ける。
  fn execute(&mut self, request: PortRequest, crash: Option<CrashPoint>) -> Option<RuntimeInput> {
    if let PortRequest::InspectWorktree { worktree, .. } = &request {
      let inspected_at = TimestampSecs::new(self.now);
      let inspection =
        WorktreeInspection { state: WorktreeState::NoPrClean, unpushed_safe: true, inspected_at, pushed_branch: None };
      self.git.set_inspection(worktree.clone(), inspection);
    }
    let driver = SyncDriver::new(self.config_path(), env());
    let mut ports = PortBundle {
      github: &mut self.github,
      orca: &mut self.orca,
      git: &mut self.git,
      host: &mut self.host,
      notifier: &mut self.notifier,
    };
    let launch_key = match &request {
      | PortRequest::StartPrepared { order, .. } => Some(order.launch.idempotency_key.clone()),
      | PortRequest::Deliver { payload, .. } if matches!(**payload, OutboxPayload::Launch(_)) => {
        if matches!(crash, Some(CrashPoint::AfterInFlightBeforeDelivery)) {
          return None;
        }
        return Some(driver.execute(&mut ports, request));
      },
      | PortRequest::Deliver { .. } => None,
      | _ => return Some(driver.execute(&mut ports, request)),
    };
    match crash {
      | Some(CrashPoint::AfterInFlightBeforeDelivery) => None,
      | Some(CrashPoint::AfterDeliveryBeforeRecord { fail_redelivery }) => {
        let _ = driver.execute(&mut ports, request);
        if let Some(key) = launch_key
          && self.orca.dispatch_for(&key).is_some()
        {
          self.lost_deliveries.insert(key.as_str().to_string());
          if fail_redelivery {
            self.orca.fail_next_lookup(key, PortError::new(PortErrorKind::Unavailable, "orca restarts too"));
          }
        }
        None
      },
      | _ => Some(driver.execute(&mut ports, request)),
    }
  }

  /// 仕掛けたクラッシュ点が実際に発火したときだけ呼ぶ（発火した点を記録して再起動する）。
  fn crash(&mut self, crash: Option<CrashPoint>, replies: Vec<ControlReply>) -> Vec<ControlReply> {
    let point = crash.expect("a crash fired only where one was armed");
    self.crash_points.insert(point.name());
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
      | Op::Observe(pick) => self.observe(*pick),
      | Op::Reload => self.reload(),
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
      | CrashPoint::AfterInFlightBeforeDelivery
      | CrashPoint::AfterDeliveryBeforeRecord { .. }
      | CrashPoint::PersistSide => {
        self.run(enqueue(self.next_issue), None);
        self.next_issue += 1;
        self.run(RuntimeInput::Timer(TimerInput::ScheduleRound), Some(point));
      },
    }
  }

  /// 既存の Issue を 1 つ閉じ、その Issue の部分データの Webhook を流す（取り直しで観測として適用される）。
  fn observe(&mut self, pick: usize) {
    let issued = self.next_issue.saturating_sub(1);
    if issued == 0 {
      return;
    }
    let target = u64::try_from(pick).expect("pick") % issued + 1;
    self.closed_issues.insert(target);
    let at = TimestampSecs::new(self.now);
    let issues = (1..=issued)
      .map(|n| IssueSnapshot {
        number: IssueNumber::new(n).expect("issue"),
        closed: self.closed_issues.contains(&n),
        is_bug: false,
        excluded_by_label: false,
        parent: None,
        blocked_by: Vec::new(),
        updated_at: at,
      })
      .collect();
    self.github.put_repo(RepoSnapshot { repo: repo(), fetch_started_at: at, issues, pull_requests: Vec::new() });
    let event =
      WebhookEvent::Reconcile { repo: repo(), pr: None, issues: vec![IssueNumber::new(target).expect("issue")] };
    let delivery = WebhookDelivery { delivery_id_hash: self.next_delivery, received_at: at, event };
    self.next_delivery += 1;
    self.run(RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)), None);
  }

  /// `max_workers` を 1 増やした設定（上限 4）を書いて再読込する。縮小はしないので拒否されない。
  fn reload(&mut self) {
    self.max_workers = (self.max_workers + 1).min(4);
    std::fs::write(self.config_path(), config_yaml(&self.db(), self.max_workers)).expect("rewrite config");
    let replies = self.run(RuntimeInput::Config(ConfigInput::ReloadRequested), None);
    assert!(
      replies.iter().all(|reply| matches!(reply, ControlReply::Reloaded(..))),
      "a growing reload is accepted: {replies:?}"
    );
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
      epoch: lease.epoch,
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

  /// 最後にクラッシュなしで配送を流し切ってから、R2・R4・R5・R6 と除外集合の補償の性質を確かめる。
  fn finish(mut self) -> Finished {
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
      assert_ne!(row.status, "dead_letter", "no failure was injected, so nothing is abandoned");
    }
    let launch_rows: Vec<&Row> =
      rows.iter().filter(|r| r.effect_type == "SpawnWorker" || r.effect_type == "ResumeWorker").collect();
    let excluded: BTreeSet<String> = launch_rows
      .iter()
      .filter(|r| r.status == "superseded" && self.lost_deliveries.contains(&r.key))
      .map(|r| r.key.clone())
      .collect();
    for row in launch_rows.iter().filter(|r| r.status == "superseded" && !excluded.contains(&r.key)) {
      assert!(!started.contains(&row.key), "R6: superseded launch {} (attempt {}) reached Orca", row.key, row.attempt);
    }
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
    let unrecorded: BTreeSet<String> = issued.difference(&delivered).cloned().collect();
    assert!(unrecorded.is_subset(&excluded), "R5: a started launch is delivered unless it is excluded: {unrecorded:?}");
    let audited = superseded_after_attempt_audits(&self.db());
    for key in &excluded {
      let dispatch = self.orca.dispatch_for(&IdempotencyKey::parse(key).expect("key")).expect("started");
      assert!(
        audited.contains_key(key) || self.orca.is_stopped(dispatch),
        "compensation: the started but superseded launch {key} is audited or interrupted"
      );
    }
    let delivered_notices =
      rows.iter().filter(|r| r.effect_type == "NotifyLieutenant" && r.status == "delivered").count();
    assert_eq!(self.notifier.distinct_keys(), delivered_notices, "R5: one notice per notice key");
    let notice_keys: BTreeSet<&str> = self.notifier.delivered().iter().map(|m| m.idempotency_key.as_str()).collect();
    for row in rows.iter().filter(|r| r.effect_type == "NotifyLieutenant" && r.status == "delivered") {
      assert!(notice_keys.contains(row.key.as_str()), "R4: delivered notice {} reached the notifier", row.key);
    }
    let handovers = rows.iter().filter(|r| r.key.starts_with("handover:")).count();
    let reconciled_lost = self.lost_deliveries.intersection(&delivered).count();
    Finished {
      crash_points: std::mem::take(&mut self.crash_points),
      handovers,
      excluded: excluded.len(),
      reconciled_lost,
    }
  }
}

/// 性質試験 1 回の観測（性質が空振りしていないことの確認に使う）。
struct Finished {
  crash_points: BTreeSet<&'static str>,
  handovers: usize,
  excluded: usize,
  reconciled_lost: usize,
}

fn env() -> EnvSnapshot {
  EnvSnapshot::from_names([SECRET_ENV])
}

/// `LaunchSupersededAfterAttempt` の監査行（冪等キー → 件数）。
fn superseded_after_attempt_audits(db: &Path) -> BTreeMap<String, usize> {
  let connection = rusqlite::Connection::open(db).expect("raw");
  let mut statement = connection
    .prepare("SELECT summary FROM audit_events WHERE event_type = 'LaunchSupersededAfterAttempt'")
    .expect("query");
  let summaries: Vec<String> =
    statement.query_map([], |row| row.get(0)).expect("rows").collect::<Result<_, _>>().expect("collect");
  let mut out = BTreeMap::new();
  for summary in summaries {
    let json: serde_json::Value = serde_json::from_str(&summary).expect("summary json");
    let key = json["key"].as_str().expect("key in summary").to_string();
    *out.entry(key).or_insert(0) += 1;
  }
  out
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
    any::<bool>().prop_map(|fail_redelivery| CrashPoint::AfterDeliveryBeforeRecord { fail_redelivery }),
    Just(CrashPoint::PersistSide),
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
    2 => (0_usize..8).prop_map(Op::Observe),
    1 => Just(Op::Reload),
    3 => crash_point().prop_map(Op::Crash),
  ]
}

fn run_ops(ops: &[Op]) -> Finished {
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

/// 5 つのクラッシュ点それぞれが、空きワーカーに割り当てる仕事の途中で実際に発火し、核を捨てて復元したこと
/// （性質が空振りしていないこと）を確かめる。応答を失った起動命令がその後に `Superseded` になる経路（除外集合）と、
/// Q13 の行を伴う再割当もそれぞれ 1 件以上通す。
#[test]
fn every_crash_point_is_exercised_with_work_in_flight() {
  let points = [
    CrashPoint::BeforeCommit,
    CrashPoint::AfterCommitBeforeSwap,
    CrashPoint::AfterInFlightBeforeDelivery,
    CrashPoint::AfterDeliveryBeforeRecord { fail_redelivery: true },
    CrashPoint::PersistSide,
  ];
  let (mut handovers, mut excluded, mut reconciled_lost) = (0, 0, 0);
  for point in points {
    let ops = [
      Op::Enqueue,
      Op::Schedule,
      Op::Crash(point),
      Op::Fail(0),
      Op::Fail(1),
      Op::Advance(399),
      Op::Advance(399),
      Op::Schedule,
      Op::Schedule,
      Op::Observe(0),
      Op::Reload,
      Op::Due,
      Op::Complete(0),
    ];
    let finished = run_ops(&ops);
    assert_eq!(finished.crash_points, BTreeSet::from([point.name()]), "{point:?} fired with work in flight");
    handovers += finished.handovers;
    excluded += finished.excluded;
    reconciled_lost += finished.reconciled_lost;
  }
  assert!(handovers > 0, "a reassignment with Q13 rows happened between crashes");
  assert_eq!(excluded, 0, "every lost start was reconciled");
  assert!(reconciled_lost > 0, "at least one launch with a lost start response was reconciled to delivered");
}

/// Issue #44 の最小反例：2 度目のクラッシュが通知の配送で起きても、再配送の失敗は応答を失った起動命令にだけ積む。
/// 以前は別の起動命令の初回の起動に失敗が当たり、後で `Superseded` になって R6 の判定で落ちていた。
#[test]
fn twice_lost_launch_never_reaches_orca_after_supersede() {
  run_ops(&[
    Op::Crash(CrashPoint::AfterDeliveryBeforeRecord { fail_redelivery: true }),
    Op::Fail(0),
    Op::Advance(30),
    Op::Crash(CrashPoint::AfterDeliveryBeforeRecord { fail_redelivery: true }),
    Op::Complete(0),
  ]);
}

/// 有効なリースの下で出した起動が一時的に失敗し（Orca は起動しない）、再配送の前にタスクが完了したら、その起動命令は
/// `Superseded` で終わり、`LaunchSupersededAfterAttempt` の監査行を 1 行残す。Orca の起動は 0 件のまま。
#[test]
fn launch_failed_under_live_lease_is_superseded_with_audit_after_completion() {
  let mut harness = Harness::new();
  harness.apply(&Op::Enqueue);
  harness.orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "orca is briefly down"));
  harness.apply(&Op::Schedule);
  let launch = outbox(&harness.db()).into_iter().find(|r| r.effect_type == "SpawnWorker").expect("launch row");
  assert_eq!((launch.status.as_str(), launch.attempt), ("failed_retry", 1), "the live-lease start failed once");
  harness.apply(&Op::Complete(0));
  for _ in 0..12 {
    harness.now += 300;
    harness.run(RuntimeInput::Timer(TimerInput::OutboxDue), None);
  }
  let row = outbox(&harness.db()).into_iter().find(|r| r.key == launch.key).expect("launch row");
  assert_eq!(row.status, "superseded", "the completed task's launch is superseded, not redelivered");
  let key = IdempotencyKey::parse(&launch.key).expect("key");
  let starts =
    harness.orca.calls().iter().filter(|call| matches!(call, OrcaCall::Start(l) if l.idempotency_key == key)).count();
  assert_eq!(starts, 1, "only the failed start under the live lease reached Orca");
  assert!(harness.orca.dispatch_for(&key).is_none(), "Orca started no worker");
  assert_eq!(harness.orca.distinct_starts(), 0);
  assert_eq!(superseded_after_attempt_audits(&harness.db()).get(&launch.key), Some(&1), "one audit row");
}
