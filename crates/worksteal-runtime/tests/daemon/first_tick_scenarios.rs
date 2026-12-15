//! RR46-007（REV46-009）：起動直後の最初のティックは、GitHub の観測を割当と配送（`ScheduleRound`・`OutboxDue`）
//! より先に回す。

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use worksteal_domain::{IssueNumber, Permille, PriorityTier};
use worksteal_runtime::{
  ControlInput, ControlReply, DaemonExit, DaemonRunner, DispatchId, EnvSnapshot, FakeClock, FakeGitHub,
  FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, GitHubPort, HostBudgetSample, IssueSnapshot, LogLevel,
  LogSink, OrcaPort, OrcaStatusPort, OrcaStatusSample, PortBundle, PortError, RepoId, RepoSnapshot, RuntimeEnvelope,
  RuntimeInput, ShutdownPlan, ShutdownSignal, StartGateVerdict, StartupOutcome, SyncDriver, TaskControl, TaskSnapshot,
  TaskSnapshotRequest, WorkerLaunch, WorktreePath,
};

use crate::harness::{Daemon, NOW, SECRET_ENV, healthy};

type Trace = Rc<RefCell<Vec<&'static str>>>;

struct TracedGitHub(FakeGitHub, Trace);

impl GitHubPort for TracedGitHub {
  fn fetch_repo_snapshot(&mut self, repo: &RepoId) -> Result<RepoSnapshot, PortError> {
    self.1.borrow_mut().push("poll");
    self.0.fetch_repo_snapshot(repo)
  }

  fn fetch_task_snapshot(&mut self, request: &TaskSnapshotRequest) -> Result<TaskSnapshot, PortError> {
    self.0.fetch_task_snapshot(request)
  }
}

/// 起動を記録し、停止の印を立てる（最初のティックだけを見る）。
struct TracedOrca(
  FakeOrca,
  Trace,
  ShutdownSignal,
  Option<(mpsc::SyncSender<worksteal_runtime::LoopMessage>, worksteal_runtime::LoopMessage)>,
);

impl OrcaPort for TracedOrca {
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict {
    self.0.check_start_gate(repo)
  }

  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError> {
    self.0.record_start(repo)
  }

  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError> {
    self.1.borrow_mut().push("launch");
    self.2.raise(ShutdownPlan::start());
    self.0.start_worker(launch)
  }

  fn lookup_worker(
    &mut self,
    key: &worksteal_runtime::IdempotencyKey,
    run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<worksteal_runtime::WorkerLookup, PortError> {
    if let Some((sender, message)) = self.3.take() {
      sender.try_send(message).expect("enqueue pause during lookup");
    }
    self.0.lookup_worker(key, run, stop)
  }
  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError> {
    self.0.stop_worker(dispatch)
  }
}

impl OrcaStatusPort for TracedOrca {
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError> {
    self.0.worker_status(dispatch)
  }
}

#[test]
fn rr46_007_the_first_tick_polls_github_before_it_assigns() {
  assert_eq!(first_tick(false), vec!["poll", "launch"]);
}

#[test]
fn sc_044_pending_pause_before_final_authorization_prevents_send() {
  assert_eq!(first_tick(true), vec!["poll"]);
}

fn first_tick(pause: bool) -> Vec<&'static str> {
  let daemon = Daemon::new();
  let env = EnvSnapshot::from_names([SECRET_ENV]);
  let config = StartupOutcome::validate_config(&daemon.config_path(), &env).expect("valid config");
  let mut core = StartupOutcome::open(config, healthy()).expect("open store");
  let enqueue = TaskControl::Enqueue {
    repo: RepoId::parse("acme/alpha").expect("repo"),
    linked_issues: vec![IssueNumber::new(7).expect("issue")],
    parent_issue: None,
    blocked_by_issues: Vec::new(),
    priority: PriorityTier::Normal,
  };
  let restarted = core.handle(RuntimeEnvelope { now: NOW, input: RuntimeInput::Restarted });
  assert!(restarted.fatal.is_none(), "the pools are reconciled first");
  let queued = core.handle(RuntimeEnvelope { now: NOW, input: RuntimeInput::Control(ControlInput::Task(enqueue)) });
  assert!(matches!(queued.replies.as_slice(), [ControlReply::Enqueued(_)]), "{:?}", queued.replies);
  assert!(queued.fatal.is_none() && queued.requests.is_empty());
  let (sender, inbox) = mpsc::sync_channel(8);
  let signal = ShutdownSignal::new();
  let log = LogSink::new(Box::new(std::io::sink()), LogLevel::Info);
  let mut runner = DaemonRunner::new(core, SyncDriver::new(daemon.config_path(), env), inbox, log)
    .with_shutdown_signal(signal.clone());
  let trace = Trace::default();
  let sample = HostBudgetSample {
    kern_num_files_ratio: Permille::new(100).expect("p"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  };
  let root = WorktreePath::parse(&daemon.dir.path().join("trees")).expect("root");
  let alpha = RepoId::parse("acme/alpha").expect("repo");
  let mut open = FakeGitHub::new();
  open.put_repo(RepoSnapshot {
    repo: alpha,
    fetch_started_at: NOW,
    issues: vec![IssueSnapshot {
      number: IssueNumber::new(7).expect("issue"),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: Vec::new(),
      updated_at: NOW,
    }],
    pull_requests: Vec::new(),
  });
  let watchdog = signal.clone();
  thread::spawn(move || {
    thread::sleep(Duration::from_secs(10));
    watchdog.raise(ShutdownPlan::start());
  });
  let mut github = TracedGitHub(open, Rc::clone(&trace));
  let during_lookup = pause.then(|| {
    let (reply, response) = mpsc::sync_channel::<worksteal_runtime::ControlResponse>(1);
    let stop = signal.clone();
    thread::spawn(move || {
      if response.recv_timeout(Duration::from_secs(5)).is_ok_and(|r| r.outcome.is_ok()) {
        stop.raise(ShutdownPlan::start());
      }
    });
    let request = worksteal_runtime::ControlRequest {
      id: "pause".into(),
      command: worksteal_runtime::ControlCommand::Pause { repo: None },
    };
    let ticket = worksteal_runtime::ControlTicket::new(Duration::from_secs(5));
    (sender.clone(), worksteal_runtime::LoopMessage::Control { request, reply, ticket })
  });
  let mut orca = TracedOrca(FakeOrca::new(), Rc::clone(&trace), signal, during_lookup);
  let (mut git, mut host, mut notifier) =
    (FakeGitWorktree::new(root), FakeHostBudget::new(sample), FakeNotifier::new());
  let mut ports =
    PortBundle { github: &mut github, orca: &mut orca, git: &mut git, host: &mut host, notifier: &mut notifier };
  assert_eq!(runner.run(Some(&mut ports), &FakeClock::new(NOW)), DaemonExit::Stopped);
  trace.borrow().clone()
}
