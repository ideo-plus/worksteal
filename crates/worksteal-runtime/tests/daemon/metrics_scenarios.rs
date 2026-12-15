//! `/metrics` の結合試験：全系列・他経路 404・他メソッド 405・秘密の非露出（ログ・本文・制御応答）。

use worksteal_runtime::{ControlCommand, DaemonExit};

use crate::harness::{Daemon, SECRET, control, http, metrics_text, post_webhook, run_daemon, shutdown};

#[test]
fn metrics_serve_every_series_and_never_expose_the_secret() {
  let daemon = Daemon::new();
  let outcome = run_daemon(&daemon, |endpoints| {
    assert!(post_webhook(endpoints.webhook, "d-1", "ping", b"{}", false).starts_with("HTTP/1.1 401 "));
    let metrics = metrics_text(endpoints.metrics);
    let not_found = http(endpoints.metrics, b"GET /secret HTTP/1.1\r\nHost: x\r\n\r\n");
    let post = http(endpoints.metrics, b"POST /metrics HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n");
    let status = control(&endpoints, "s", ControlCommand::Status { repo: None }).outcome.expect("status");
    shutdown(&endpoints);
    (metrics, not_found, post, status.to_string())
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  let (metrics, not_found, post, status) = outcome.client;
  assert!(metrics.starts_with("HTTP/1.1 200 OK\r\n"), "{metrics}");
  assert!(metrics.contains("Content-Type: text/plain; version=0.0.4; charset=utf-8\r\n"));
  assert_eq!(metrics.matches("# TYPE worksteal_").count(), 15, "{metrics}");
  assert!(metrics.contains("worksteal_active_workers{repo=\"acme/alpha\"} 0\n"), "{metrics}");
  assert!(metrics.contains("worksteal_host_kern_num_files_permille 100\n"), "the tick sampled the host");
  assert!(not_found.starts_with("HTTP/1.1 404 "), "{not_found}");
  assert!(post.starts_with("HTTP/1.1 405 ") && post.contains("Allow: GET"), "{post}");
  for surface in [&metrics, &status, &outcome.log] {
    assert!(!surface.contains(SECRET), "the webhook secret never leaves the process");
    assert!(!surface.contains("/tmp/"), "no absolute paths in metrics, control answers, or logs");
  }
}

/// 試験のスレッドから進められる時計。
#[derive(Clone)]
struct SharedClock(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl worksteal_runtime::ClockPort for SharedClock {
  fn now_secs(&self) -> worksteal_domain::TimestampSecs {
    worksteal_domain::TimestampSecs::new(self.now_millis() / 1000)
  }

  fn now_millis(&self) -> u64 {
    self.0.load(std::sync::atomic::Ordering::SeqCst)
  }
}

/// Orca への呼び出し（`worker_status` を含む全部）を数える。
struct CountingOrca {
  inner: worksteal_runtime::FakeOrca,
  calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
  called: std::sync::mpsc::Sender<()>,
}

impl CountingOrca {
  fn count(&self) {
    self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let _ = self.called.send(());
  }
}

impl worksteal_runtime::OrcaPort for CountingOrca {
  fn check_start_gate(&mut self, repo: &worksteal_runtime::RepoId) -> worksteal_runtime::StartGateVerdict {
    self.count();
    self.inner.check_start_gate(repo)
  }

  fn record_start(&mut self, repo: &worksteal_runtime::RepoId) -> Result<(), worksteal_runtime::PortError> {
    self.count();
    self.inner.record_start(repo)
  }

  fn start_worker(
    &mut self,
    launch: &worksteal_runtime::WorkerLaunch,
  ) -> Result<worksteal_runtime::DispatchId, worksteal_runtime::PortError> {
    self.count();
    self.inner.start_worker(launch)
  }

  fn lookup_worker(
    &mut self,
    key: &worksteal_runtime::IdempotencyKey,
    run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<worksteal_runtime::WorkerLookup, worksteal_runtime::PortError> {
    self.count();
    self.inner.lookup_worker(key, run, stop)
  }

  fn stop_worker(&mut self, dispatch: &worksteal_runtime::DispatchId) -> Result<(), worksteal_runtime::PortError> {
    self.count();
    self.inner.stop_worker(dispatch)
  }
}

impl worksteal_runtime::OrcaStatusPort for CountingOrca {
  fn worker_status(
    &mut self,
    dispatch: &worksteal_runtime::DispatchId,
  ) -> Result<worksteal_runtime::OrcaStatusSample, worksteal_runtime::PortError> {
    self.count();
    self.inner.worker_status(dispatch)
  }
}

fn ask(sender: &std::sync::mpsc::SyncSender<worksteal_runtime::LoopMessage>, command: ControlCommand) {
  let (reply, answer) = std::sync::mpsc::sync_channel(1);
  let message = worksteal_runtime::LoopMessage::Control {
    request: worksteal_runtime::ControlRequest { id: "c".into(), command },
    reply,
    ticket: worksteal_runtime::ControlTicket::new(std::time::Duration::from_secs(30)),
  };
  sender.send(message).expect("loop is alive");
  answer.recv_timeout(std::time::Duration::from_secs(30)).expect("answered").outcome.expect("accepted");
}

/// PRRT_kwDOWNkIuc7C_yjz：`/metrics` の描画は読み取りだけで、ティックの間に期限を迎えた配送の再試行を始めない。
/// PRRT_kwDOWNkIuc7DBb0j：待ち時間に頼らず、再読込の後に始まったティック（終わると次の期限が 300 秒先になる）を
/// 印で捉え、そのティックが終わったことを制御要求の応答で確かめてから時計を進める。
#[test]
fn a_metrics_scrape_never_runs_a_due_delivery() {
  use std::sync::Arc;
  use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
  use std::sync::mpsc;
  use std::time::Duration;

  use worksteal_runtime::{
    DaemonRunner, EnvSnapshot, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, HostBudgetSample,
    LogLevel, LogSink, LoopMessage, PortBundle, PortError, PortErrorKind, ShutdownPlan, StartupOutcome, SyncDriver,
    WorktreePath,
  };

  use crate::harness::{Mark, NOW, SECRET_ENV, TickedHost, Traced, healthy};

  let daemon = Daemon::new();
  let env = EnvSnapshot::from_names([SECRET_ENV]);
  let config = StartupOutcome::validate_config(&daemon.config_path(), &env).expect("valid config");
  let core = StartupOutcome::open(config, healthy()).expect("open store");
  let (sender, inbox) = std::sync::mpsc::sync_channel(16);
  let driver = SyncDriver::new(daemon.config_path(), env);
  let log = LogSink::new(Box::new(std::io::sink()), LogLevel::Info);
  let mut runner = DaemonRunner::new(core, driver, inbox, log);
  let clock = SharedClock(Arc::new(AtomicU64::new(NOW.get() * 1000)));
  let calls = Arc::new(AtomicUsize::new(0));
  let (called, first_call) = mpsc::channel();
  let (marks, observed) = mpsc::channel();
  let config_path = daemon.config_path();
  let client = {
    let (clock, calls) = (clock.clone(), calls.clone());
    std::thread::spawn(move || {
      let next = |wanted: Mark| loop {
        if observed.recv_timeout(Duration::from_secs(30)).expect("the loop is alive") == wanted {
          break;
        }
      };
      let repo = worksteal_runtime::RepoId::parse("acme/alpha").expect("repo");
      let issues = vec![worksteal_domain::IssueNumber::new(7).expect("issue")];
      let priority = worksteal_domain::PriorityTier::Normal;
      ask(&sender, ControlCommand::Enqueue { repo, issues, parent_issue: None, priority });
      first_call.recv_timeout(Duration::from_secs(30)).expect("the tick tried the launch");
      let yaml = std::fs::read_to_string(&config_path).expect("yaml");
      std::fs::write(&config_path, yaml.replace("tick_interval_sec: 1", "tick_interval_sec: 300")).expect("rewrite");
      ask(&sender, ControlCommand::Reload);
      next(Mark::Reload);
      next(Mark::Tick);
      ask(&sender, ControlCommand::Status { repo: None });
      clock.0.fetch_add(600_000, Ordering::SeqCst);
      let before = calls.load(Ordering::SeqCst);
      let (reply, answer) = std::sync::mpsc::sync_channel(1);
      sender.send(LoopMessage::Metrics { reply }).expect("loop is alive");
      let text = answer.recv_timeout(Duration::from_secs(10)).expect("metrics rendered");
      let after = calls.load(Ordering::SeqCst);
      sender.send(LoopMessage::Shutdown(ShutdownPlan::start())).expect("loop is alive");
      (before, after, text)
    })
  };
  let root = WorktreePath::parse(&daemon.dir.path().join("trees")).expect("root");
  let sample = HostBudgetSample {
    kern_num_files_ratio: worksteal_domain::Permille::new(100).expect("p"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  };
  let mut fake_orca = FakeOrca::new();
  fake_orca.fail_next_start(PortError::new(PortErrorKind::Unavailable, "orca is down"));
  let mut orca = CountingOrca { inner: fake_orca, calls, called };
  let (mut github, mut git) = (FakeGitHub::new(), FakeGitWorktree::new(root));
  let mut host = TickedHost { inner: FakeHostBudget::new(sample), marks: marks.clone() };
  let mut notifier = FakeNotifier::new();
  let bundle =
    PortBundle { github: &mut github, orca: &mut orca, git: &mut git, host: &mut host, notifier: &mut notifier };
  let mut ports = Traced { bundle, marks, rearm: None };
  let exit = runner.run(Some(&mut ports), &clock);
  let (before, after, text) = client.join().expect("client");
  assert_eq!(exit, DaemonExit::Stopped);
  assert!(before > 0, "the first launch attempt failed and left a retry");
  assert!(text.contains("worksteal_outbox_entries"), "{text}");
  assert_eq!(after, before, "the scrape did not run the due retry");
}

#[test]
fn every_successful_poll_logs_the_repository_and_its_snapshot_counts() {
  let daemon = Daemon::new();
  let outcome = run_daemon(&daemon, |endpoints| {
    let status = control(&endpoints, "s", ControlCommand::Status { repo: None });
    shutdown(&endpoints);
    status
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  let polled: Vec<&str> = outcome.log.lines().filter(|line| line.contains("\"event\":\"poll_completed\"")).collect();
  assert!(!polled.is_empty(), "the first tick polls once: {}", outcome.log);
  for line in polled {
    assert!(line.contains("\"level\":\"info\"") && line.contains("\"repo\":\"acme/alpha\""), "{line}");
    assert!(line.contains("\"issues\":0") && line.contains("\"pull_requests\":0"), "{line}");
  }
}
