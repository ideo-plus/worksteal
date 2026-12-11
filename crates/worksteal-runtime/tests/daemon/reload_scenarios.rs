//! RR46-006：`DaemonRunner` の再読込は、核が適用したときだけポートの持ち主を組み直したものへ差し替える。

use std::sync::mpsc;
use std::time::Duration;

use worksteal_domain::Permille;
use worksteal_runtime::{
  ConfigErrorCode, ConfigViolation, ControlCommand, ControlErrorCode, ControlRequest, ControlResponse, ControlTicket,
  DaemonExit, DaemonPorts, DaemonRunner, EnvSnapshot, FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget,
  FakeNotifier, FakeOrca, FieldPath, HostBudgetSample, LogLevel, LogSink, LoopMessage, PortBundle, ShutdownPlan,
  StartupOutcome, SyncDriver, ValidatedConfig, WorktreePath,
};

use crate::harness::{Daemon, NOW, SECRET_ENV, healthy};

/// 印（`mark`）の付いた持ち主。`rebuild` は印を 1 つ進めた新しい持ち主を返すか、`refuse` なら違反を返す。
struct Marked {
  mark: u32,
  refuse: bool,
  root: WorktreePath,
  github: FakeGitHub,
  orca: FakeOrca,
  git: FakeGitWorktree,
  host: FakeHostBudget,
  notifier: FakeNotifier,
}

impl Marked {
  fn new(mark: u32, refuse: bool, root: WorktreePath) -> Self {
    let sample = HostBudgetSample {
      kern_num_files_ratio: Permille::new(100).expect("p"),
      active_lean_builds: 0,
      active_apalache_runs: 0,
    };
    Self {
      mark,
      refuse,
      github: FakeGitHub::new(),
      orca: FakeOrca::new(),
      git: FakeGitWorktree::new(root.clone()),
      host: FakeHostBudget::new(sample),
      notifier: FakeNotifier::new(),
      root,
    }
  }
}

impl DaemonPorts for Marked {
  fn bundle(&mut self) -> PortBundle<'_> {
    PortBundle {
      github: &mut self.github,
      orca: &mut self.orca,
      git: &mut self.git,
      host: &mut self.host,
      notifier: &mut self.notifier,
    }
  }

  fn rebuild(&self, _config: &ValidatedConfig) -> Result<Option<Self>, ConfigViolation> {
    if self.refuse {
      return Err(ConfigViolation::new(ConfigErrorCode::Inconsistent, FieldPath::root(), "test-only refusal"));
    }
    Ok(Some(Self::new(self.mark + 1, false, self.root.clone())))
  }
}

struct Reloaded {
  answer: ControlResponse,
  mark: u32,
  hash_kept: bool,
  max_workers: u16,
}

/// 設定を `rewrite` で書き換え、制御ソケットの `reload` を 1 回送ってから止める。
fn reload(refuse: bool, rewrite: impl Fn(String) -> String) -> Reloaded {
  let daemon = Daemon::new();
  let env = EnvSnapshot::from_names([SECRET_ENV]);
  let config = StartupOutcome::validate_config(&daemon.config_path(), &env).expect("valid config");
  let core = StartupOutcome::open(config, healthy()).expect("open store");
  let before = core.view().config().config_hash();
  let yaml = std::fs::read_to_string(daemon.config_path()).expect("yaml");
  std::fs::write(daemon.config_path(), rewrite(yaml)).expect("rewrite");
  let (sender, inbox) = mpsc::sync_channel(8);
  let (reply, answer) = mpsc::sync_channel(1);
  let request = ControlRequest { id: "rl".into(), command: ControlCommand::Reload };
  sender
    .try_send(LoopMessage::Control { request, reply, ticket: ControlTicket::new(Duration::from_secs(30)) })
    .expect("queued");
  let answered = std::thread::spawn(move || {
    let answer = answer.recv_timeout(Duration::from_secs(20));
    let _ = sender.send(LoopMessage::Shutdown(ShutdownPlan::start()));
    answer
  });
  let driver = SyncDriver::new(daemon.config_path(), env);
  let log = LogSink::new(Box::new(std::io::sink()), LogLevel::Info);
  let mut runner = DaemonRunner::new(core, driver, inbox, log, false);
  let mut owner = Marked::new(1, refuse, WorktreePath::parse(&daemon.dir.path().join("trees")).expect("root"));
  assert_eq!(runner.run(Some(&mut owner), &FakeClock::new(NOW)), DaemonExit::Stopped);
  let config = runner.core().view().config();
  Reloaded {
    answer: answered.join().expect("client").expect("answered"),
    mark: owner.mark,
    hash_kept: config.config_hash() == before,
    max_workers: config.repositories()[0].max_workers.get(),
  }
}

fn more_workers(yaml: String) -> String {
  yaml.replace("max_workers: 1", "max_workers: 2")
}

#[test]
fn rr46_006_an_applied_reload_swaps_in_the_rebuilt_ports() {
  let applied = reload(false, more_workers);
  assert!(applied.answer.outcome.is_ok(), "{:?}", applied.answer);
  assert_eq!(applied.mark, 2, "the rebuilt owner replaced the old one");
  assert!(!applied.hash_kept);
  assert_eq!(applied.max_workers, 2);
}

#[test]
fn rr46_006_a_failed_rebuild_keeps_the_configuration_and_the_ports() {
  let refused = reload(true, more_workers);
  assert_eq!(refused.answer.outcome, Err(ControlErrorCode::ConfigInvalid));
  assert_eq!(refused.mark, 1, "the old owner is kept");
  assert!(refused.hash_kept, "the config_hash is unchanged");
  assert_eq!(refused.max_workers, 1);
}

#[test]
fn rr46_006_a_restart_required_reload_keeps_the_ports() {
  let refused = reload(false, |yaml| yaml.replace("worksteal.db", "moved.db"));
  assert_eq!(refused.answer.outcome, Err(ControlErrorCode::RestartRequired));
  assert_eq!(refused.mark, 1, "the rebuilt owner is discarded");
  assert!(refused.hash_kept);
}

/// PRRT_kwDOWNkIuc7DBb0e：`SIGHUP` が途切れず着弾し続けても、期限を迎えたティックと受け口に積まれた入力は
/// 飢えない（再読込の合間に受け口へ 1 手番を譲り、期限を迎えたティックは再読込より先に回す）。
#[test]
fn a_sighup_storm_starves_neither_due_ticks_nor_queued_messages() {
  use worksteal_runtime::ShutdownSignal;

  use crate::harness::{Mark, TickedHost, Traced};

  let daemon = Daemon::new();
  let env = EnvSnapshot::from_names([SECRET_ENV]);
  let config = StartupOutcome::validate_config(&daemon.config_path(), &env).expect("valid config");
  let core = StartupOutcome::open(config, healthy()).expect("open store");
  let (sender, inbox) = mpsc::sync_channel(8);
  let (reply, rendered) = mpsc::sync_channel(1);
  sender.try_send(LoopMessage::Metrics { reply }).expect("queued");
  let signal = ShutdownSignal::new();
  signal.request_reload();
  let (marks, observed) = mpsc::channel();
  let client = {
    let signal = signal.clone();
    std::thread::spawn(move || {
      let deadline = std::time::Instant::now() + Duration::from_secs(10);
      let left = || deadline.saturating_duration_since(std::time::Instant::now());
      let served = rendered.recv_timeout(left()).is_ok();
      let mut reloaded = false;
      let mut ticked_amid_reloads = false;
      while let Ok(mark) = observed.recv_timeout(left()) {
        reloaded |= mark == Mark::Reload;
        if reloaded && mark == Mark::Tick {
          ticked_amid_reloads = true;
          break;
        }
      }
      signal.raise(ShutdownPlan::start());
      drop(sender);
      (served, reloaded, ticked_amid_reloads)
    })
  };
  let driver = SyncDriver::new(daemon.config_path(), env);
  let log = LogSink::new(Box::new(std::io::sink()), LogLevel::Info);
  let mut runner = DaemonRunner::new(core, driver, inbox, log, false).with_shutdown_signal(signal.clone());
  let mut owner = Marked::new(1, false, WorktreePath::parse(&daemon.dir.path().join("trees")).expect("root"));
  let sample = HostBudgetSample {
    kern_num_files_ratio: Permille::new(100).expect("p"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  };
  let mut host = TickedHost { inner: FakeHostBudget::new(sample), marks: marks.clone() };
  let bundle = PortBundle {
    github: &mut owner.github,
    orca: &mut owner.orca,
    git: &mut owner.git,
    host: &mut host,
    notifier: &mut owner.notifier,
  };
  let mut traced = Traced { bundle, marks, rearm: Some(signal) };
  assert_eq!(runner.run(Some(&mut traced), &FakeClock::new(NOW)), DaemonExit::Stopped);
  let (served, reloaded, ticked) = client.join().expect("client");
  assert!(served, "the queued /metrics request was answered between reloads");
  assert!(reloaded, "the storm kept reloading");
  assert!(ticked, "a due tick ran while SIGHUP kept arriving");
}
