//! RR46-003・RR46-010：停止の印はループの受け口が詰まっていても即座に効き、期限を過ぎた停止の後は次の配送や
//! 起動命令の残りの段を始めない。

use std::sync::mpsc::{self, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

use worksteal_domain::{FencingEpoch, Permille};
use worksteal_runtime::{
  ChildWorktreePlan, ControlCommand, ControlRequest, ControlTicket, DaemonExit, DaemonRunner, EnvSnapshot, FakeClock,
  FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, GitWorktreePort, HostBudgetPort,
  HostBudgetSample, LogLevel, LogSink, LoopMessage, PortBundle, PortError, ShutdownPlan, ShutdownSignal,
  StartupOutcome, SyncDriver, TaskUlid, WorktreeActivity, WorktreeInspection, WorktreePath,
};

use crate::harness::{Daemon, NOW, SECRET_ENV, healthy};

fn sample() -> HostBudgetSample {
  HostBudgetSample {
    kern_num_files_ratio: Permille::new(100).expect("p"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  }
}

fn runner(
  daemon: &Daemon,
  capacity: usize,
) -> (DaemonRunner<worksteal_runtime::SqliteStore>, mpsc::SyncSender<LoopMessage>) {
  let env = EnvSnapshot::from_names([SECRET_ENV]);
  let config = StartupOutcome::validate_config(&daemon.config_path(), &env).expect("valid config");
  let core = StartupOutcome::open(config, healthy()).expect("open store");
  let (sender, inbox) = mpsc::sync_channel(capacity);
  let driver = SyncDriver::new(daemon.config_path(), env);
  let log = LogSink::new(Box::new(std::io::sink()), LogLevel::Info);
  (DaemonRunner::new(core, driver, inbox, log, false), sender)
}

struct SlowHost(FakeHostBudget, Duration);

impl HostBudgetPort for SlowHost {
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError> {
    thread::sleep(self.1);
    self.0.sample_budget()
  }

  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError> {
    self.0.probe_activity(worktree)
  }
}

/// RR46-010：ティックが遅い間に受け口が満杯（256 件）になり、停止のメッセージを送れなくても、シグナルのスレッドが
/// 立てる印でループは今の段の後に止まる（残りの段の GitHub の観測は始めない）。
#[test]
fn rr46_010_a_jammed_inbox_never_hides_the_shutdown() {
  let daemon = Daemon::new();
  let (runner, sender) = runner(&daemon, 256);
  let signal = ShutdownSignal::new();
  let mut runner = runner.with_shutdown_signal(signal.clone());
  for _ in 0..256 {
    sender.try_send(LoopMessage::WebhookResult("busy")).expect("room in the inbox");
  }
  let raiser = thread::spawn(move || {
    thread::sleep(Duration::from_millis(300));
    signal.raise(ShutdownPlan::start());
    let full = matches!(sender.try_send(LoopMessage::Shutdown(ShutdownPlan::start())), Err(TrySendError::Full(_)));
    (full, Instant::now(), sender)
  });
  let root = WorktreePath::parse(&daemon.dir.path().join("trees")).expect("root");
  let (mut github, mut host) = (FakeGitHub::new(), SlowHost(FakeHostBudget::new(sample()), Duration::from_secs(1)));
  let (mut orca, mut git, mut notifier) = (FakeOrca::new(), FakeGitWorktree::new(root), FakeNotifier::new());
  let mut ports =
    PortBundle { github: &mut github, orca: &mut orca, git: &mut git, host: &mut host, notifier: &mut notifier };
  let exit = runner.run(Some(&mut ports), &FakeClock::new(NOW));
  let ended = Instant::now();
  let (full, raised, _sender) = raiser.join().expect("raiser");
  assert!(full, "the shutdown message could not be queued behind 256 messages");
  assert_eq!(exit, DaemonExit::Stopped);
  assert!(ended.duration_since(raised) < Duration::from_secs(2), "only the running stage finished");
  assert!(github.calls().is_empty(), "the GitHub stage after the slow sample never starts");
}

/// 防護を置いた時点で、期限の切れた停止を立てる。
struct StoppingGit {
  inner: FakeGitWorktree,
  signal: ShutdownSignal,
}

impl GitWorktreePort for StoppingGit {
  fn inspect_worktree(&mut self, target: &WorktreePath) -> Result<WorktreeInspection, PortError> {
    self.inner.inspect_worktree(target)
  }

  fn prepare_child_worktree(&mut self, plan: &ChildWorktreePlan) -> Result<WorktreePath, PortError> {
    self.inner.prepare_child_worktree(plan)
  }

  fn install_push_guard(
    &mut self,
    worktree: &WorktreePath,
    task: &TaskUlid,
    epoch: FencingEpoch,
  ) -> Result<(), PortError> {
    self.signal.raise(ShutdownPlan::within(Duration::ZERO));
    self.inner.install_push_guard(worktree, task, epoch)
  }
}

fn enqueue(issue: u64) -> LoopMessage {
  let command = ControlCommand::Enqueue {
    repo: worksteal_runtime::RepoId::parse("acme/alpha").expect("repo"),
    issues: vec![worksteal_domain::IssueNumber::new(issue).expect("issue")],
    parent_issue: None,
    priority: worksteal_domain::PriorityTier::Normal,
  };
  let (reply, _answer) = mpsc::sync_channel(1);
  LoopMessage::Control {
    request: ControlRequest { id: format!("e{issue}"), command },
    reply,
    ticket: ControlTicket::new(Duration::from_secs(30)),
  }
}

/// RR46-003：起動命令 2 件の 1 件目で防護を置いた直後に期限切れの停止を受けると、1 件目の `start_worker` も
/// 2 件目の配送も始めない。準備を始めた 1 件目だけが `InFlight` で、2 件目の試行は予約しない。
#[test]
fn rr46_003_an_expired_shutdown_starts_no_further_launch_step() {
  let daemon = Daemon::new();
  let yaml = std::fs::read_to_string(daemon.config_path()).expect("yaml").replace("max_workers: 1", "max_workers: 2");
  std::fs::write(daemon.config_path(), yaml).expect("rewrite");
  let (runner, sender) = runner(&daemon, 16);
  let signal = ShutdownSignal::new();
  let mut runner = runner.with_shutdown_signal(signal.clone());
  sender.try_send(enqueue(7)).expect("queued");
  sender.try_send(enqueue(8)).expect("queued");
  let root = WorktreePath::parse(&daemon.dir.path().join("trees")).expect("root");
  let (mut github, mut host) = (FakeGitHub::new(), FakeHostBudget::new(sample()));
  let (mut orca, mut notifier) = (FakeOrca::new(), FakeNotifier::new());
  let mut git = StoppingGit { inner: FakeGitWorktree::new(root), signal };
  let mut ports =
    PortBundle { github: &mut github, orca: &mut orca, git: &mut git, host: &mut host, notifier: &mut notifier };
  let exit = runner.run(Some(&mut ports), &FakeClock::new(NOW));
  assert_eq!(exit, DaemonExit::Stopped);
  assert!(runner.shutdown_plan().is_some_and(|plan| plan.remaining() == Duration::ZERO), "the plan had expired");
  assert_eq!(orca.distinct_starts(), 0, "no worker is started after the expired shutdown");
  let view = runner.core().view();
  let launches: Vec<_> =
    view.outbox().iter().filter(|row| row.is_launch()).map(|row| (row.status.column(), row.attempts)).collect();
  assert_eq!(
    launches,
    [("in_flight", 0), ("pending", 0)],
    "preparation stopped before either launch used a send attempt"
  );
}

/// PRRT_kwDOWNkIuc7C_ykP：クライアントのスレッドが停止を送る前に panic しても、ハーネスはループを止めて後始末を
/// 済ませ、クライアントの panic をそのまま試験へ伝える。
#[test]
fn a_panicking_client_stops_the_runner_and_its_panic_reaches_the_test() {
  let (done, finished) = mpsc::channel();
  thread::spawn(move || {
    let daemon = Daemon::new();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
      crate::harness::run_daemon(&daemon, |_| -> () { panic!("the client failed on purpose") })
    }));
    let message = outcome.err().and_then(|payload| payload.downcast_ref::<&str>().map(|text| (*text).to_string()));
    let _ = done.send(message);
  });
  let message = finished.recv_timeout(Duration::from_secs(30)).expect("the runner stopped after the client panicked");
  assert_eq!(message.as_deref(), Some("the client failed on purpose"));
}
