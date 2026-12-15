//! デーモンの結合試験の部品：実ソケットの受信口・単一イベントループ（試験のスレッド）・決定論フェイクのポート。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use serde_json::Value;
use sha2::Sha256;
use tempfile::TempDir;
use worksteal_domain::{GlobalHostBudget, Permille, TimestampSecs};
use worksteal_runtime::{
  ActivityProbe, ControlClient, ControlCommand, ControlRequest, ControlResponse, ControlSocketServer, DaemonExit,
  DaemonRunner, DispatchId, EnvSnapshot, FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier,
  FakeOrca, GitHubPort, HostBudgetPort, HostBudgetSample, LieutenantMessage, LieutenantNotifierPort, ListenerSet,
  LocalWebhookServer, LogLevel, LogSink, LoopMessage, MetricsHttpServer, OrcaPort, OrcaStatusPort, OrcaStatusSample,
  PortBundle, PortError, RepoId, RepoSnapshot, SecretValue, ShutdownPlan, ShutdownSignal, SocketPath, StartGateVerdict,
  StartupOutcome, SyncDriver, TaskSnapshot, TaskSnapshotRequest, WorkerLaunch, WorktreeActivity, WorktreePath,
};

pub const SECRET_ENV: &str = "WS_TEST_WEBHOOK_SECRET";
/// 番兵：ログ・`/metrics`・制御ソケットの応答に現れてはならない秘密の値。
pub const SECRET: &str = "sentinel-6f1c2d8a9b3e4f50a7c1d2e3f4a5b6c7";
pub const NOW: TimestampSecs = TimestampSecs::new(1_800_000_000);

pub struct Daemon {
  pub dir: TempDir,
  pub socket: SocketPath,
}

impl Daemon {
  pub fn new() -> Self {
    let dir = tempfile::Builder::new().prefix("wsd").tempdir_in("/tmp").expect("short tempdir");
    let socket = SocketPath::for_work_dir(&dir.path().join("w").display().to_string()).expect("socket");
    let yaml = format!(
      "schema_version: 1\ndaemon:\n  work_dir: {w}\n  tick_interval_sec: 1\n  log_level: debug\nstorage:\n  sqlite_path: {db}\n\
       webhook:\n  secret_env: {SECRET_ENV}\nrepositories:\n  - repo: acme/alpha\n    orca_repo_id: 00000000-0000-4000-8000-000000000000\n    \
       local_clone_path: /srv/repos/r0\n    lieutenant_bot: lieutenant\n    max_workers: 1\n    allowed_agents: [antigravity]\n    \
       allowed_models: [gemini-4-neon-medium]\n",
      w = dir.path().join("w").display(),
      db = dir.path().join("s").join("worksteal.db").display(),
    );
    std::fs::write(dir.path().join("worksteal.yaml"), yaml).expect("config");
    Self { dir, socket }
  }

  pub fn config_path(&self) -> PathBuf {
    self.dir.path().join("worksteal.yaml")
  }
}

/// 受信口の宛先とループへの送り口。クライアントのスレッドへ渡す。
#[derive(Clone)]
pub struct Endpoints {
  pub socket: SocketPath,
  pub webhook: SocketAddr,
  pub metrics: SocketAddr,
  pub inbox: SyncSender<LoopMessage>,
  pub slowdown: Slowdown,
}

/// 配送（`start_worker`・`stop_worker`・`record_start`・副官への通知）だけを、`arm` の後で `delay` ずつ遅らせる。
/// ティックの標本（`worker_status`）や観測は遅らせない。
#[derive(Clone, Default)]
pub struct Slowdown {
  armed: Arc<AtomicBool>,
  delay: Duration,
  calls: Arc<AtomicUsize>,
}

impl Slowdown {
  pub fn arm(&self) {
    self.armed.store(true, Ordering::SeqCst);
  }

  /// 遅らせた呼び出しの数。
  pub fn calls(&self) -> usize {
    self.calls.load(Ordering::SeqCst)
  }

  fn pause(&self) {
    if self.armed.load(Ordering::SeqCst) {
      self.calls.fetch_add(1, Ordering::SeqCst);
      thread::sleep(self.delay);
    }
  }
}

struct SlowOrca<'a> {
  inner: &'a mut FakeOrca,
  slowdown: Slowdown,
}

impl OrcaPort for SlowOrca<'_> {
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict {
    self.inner.check_start_gate(repo)
  }

  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError> {
    self.slowdown.pause();
    self.inner.record_start(repo)
  }

  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError> {
    self.slowdown.pause();
    self.inner.start_worker(launch)
  }

  fn lookup_worker(
    &mut self,
    key: &worksteal_runtime::IdempotencyKey,
    run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<worksteal_runtime::WorkerLookup, PortError> {
    self.inner.lookup_worker(key, run, stop)
  }
  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError> {
    self.slowdown.pause();
    self.inner.stop_worker(dispatch)
  }
}

impl OrcaStatusPort for SlowOrca<'_> {
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError> {
    self.inner.worker_status(dispatch)
  }
}

struct SlowNotifier<'a> {
  inner: &'a mut FakeNotifier,
  slowdown: Slowdown,
}

impl LieutenantNotifierPort for SlowNotifier<'_> {
  fn deliver(&mut self, message: &LieutenantMessage) -> Result<(), PortError> {
    self.slowdown.pause();
    self.inner.deliver(message)
  }
}

/// フェイクのポート。
pub struct Ports {
  pub github: FakeGitHub,
  pub orca: FakeOrca,
  pub git: FakeGitWorktree,
  pub host: FakeHostBudget,
  pub notifier: FakeNotifier,
}

pub struct Outcome<T> {
  pub exit: DaemonExit,
  pub client: T,
  pub log: String,
  pub ports: Ports,
  pub stopped_in_time: bool,
}

/// 遅い外部コマンドの代わり。`host_first` は最初のホスト資源の標本だけ、`host`・`github` は毎回の呼び出しを遅らせる。
/// `delivery` は `Slowdown::arm` の後の配送の呼び出しを遅らせる。
#[derive(Clone, Copy, Default)]
pub struct Delays {
  pub host_first: Duration,
  pub host: Duration,
  pub github: Duration,
  pub delivery: Duration,
}

struct SlowHost<'a> {
  inner: &'a mut FakeHostBudget,
  delays: Delays,
  sampled: bool,
}

impl HostBudgetPort for SlowHost<'_> {
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError> {
    let first = if self.sampled { Duration::ZERO } else { self.delays.host_first };
    self.sampled = true;
    thread::sleep(first + self.delays.host);
    self.inner.sample_budget()
  }

  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError> {
    self.inner.probe_activity(worktree)
  }

  fn probe_activities(&mut self, worktrees: &[WorktreePath]) -> ActivityProbe {
    self.inner.probe_activities(worktrees)
  }
}

struct SlowGitHub<'a> {
  inner: &'a mut FakeGitHub,
  delay: Duration,
}

impl GitHubPort for SlowGitHub<'_> {
  fn fetch_repo_snapshot(&mut self, repo: &RepoId) -> Result<RepoSnapshot, PortError> {
    thread::sleep(self.delay);
    self.inner.fetch_repo_snapshot(repo)
  }

  fn fetch_task_snapshot(&mut self, request: &TaskSnapshotRequest) -> Result<TaskSnapshot, PortError> {
    self.inner.fetch_task_snapshot(request)
  }
}

#[derive(Clone)]
struct Captured(Sender<Vec<u8>>);

impl Write for Captured {
  fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
    let _ = self.0.send(buf.to_vec());
    Ok(buf.len())
  }

  fn flush(&mut self) -> std::io::Result<()> {
    Ok(())
  }
}

pub fn healthy() -> GlobalHostBudget {
  GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(100).expect("permille"),
    max_kern_num_files_permille: Permille::new(900).expect("permille"),
    active_lean_builds: 0,
    max_lean_builds: 1,
    active_apalache_runs: 0,
    max_apalache_runs: 1,
  }
}

/// クライアントが停止を送る前に panic で抜けたら、停止の印を立ててループを止める（正常に抜けるときは、
/// クライアントが送った停止の前に積んだ入力をループが処理し終えるよう、印を立てない）。
struct StopOnExit(ShutdownSignal);

impl Drop for StopOnExit {
  fn drop(&mut self) {
    if thread::panicking() {
      self.0.raise(ShutdownPlan::start());
    }
  }
}

/// 受信口を立て、`client` を別スレッドで走らせながら、このスレッドでループを回す。`client` は最後に停止を送る。
pub fn run_daemon<T: Send + 'static>(
  daemon: &Daemon,
  client: impl FnOnce(Endpoints) -> T + Send + 'static,
) -> Outcome<T> {
  run_daemon_with(daemon, Delays::default(), client)
}

/// `run_daemon` に、遅い外部コマンドの代わり（`delays`）を挟む。
pub fn run_daemon_with<T: Send + 'static>(
  daemon: &Daemon,
  delays: Delays,
  client: impl FnOnce(Endpoints) -> T + Send + 'static,
) -> Outcome<T> {
  let env = EnvSnapshot::from_names([SECRET_ENV]);
  let config = StartupOutcome::validate_config(&daemon.config_path(), &env).expect("valid config");
  let core = StartupOutcome::open(config, healthy()).expect("open store");
  let (inbox_sender, inbox) = mpsc::sync_channel(256);
  let mut listeners = ListenerSet::new();
  listeners
    .spawn_control(ControlSocketServer::bind(&daemon.socket).expect("bind control"), inbox_sender.clone())
    .expect("control");
  let (deliveries_sender, deliveries) = mpsc::sync_channel(64);
  let secret = SecretValue::from_string(SECRET.to_string()).expect("secret");
  let webhook = LocalWebhookServer::bind(
    "127.0.0.1:0".parse().expect("addr"),
    65_536,
    secret,
    deliveries_sender,
    FakeClock::new(NOW),
  )
  .expect("bind webhook");
  let webhook_addr = webhook.local_addr().expect("addr");
  listeners.spawn_webhook(webhook, deliveries, inbox_sender.clone()).expect("webhook");
  let metrics = MetricsHttpServer::bind("127.0.0.1:0".parse().expect("addr"), "/metrics").expect("bind metrics");
  let metrics_addr = metrics.local_addr().expect("addr");
  listeners.spawn_metrics(metrics, inbox_sender.clone()).expect("metrics");
  let slowdown = Slowdown { delay: delays.delivery, ..Slowdown::default() };
  let endpoints = Endpoints {
    socket: daemon.socket.clone(),
    webhook: webhook_addr,
    metrics: metrics_addr,
    inbox: inbox_sender,
    slowdown: slowdown.clone(),
  };
  let signal = ShutdownSignal::new();
  let stop_on_exit = StopOnExit(signal.clone());
  let client = thread::spawn(move || {
    let _stop_on_exit = stop_on_exit;
    client(endpoints)
  });

  let (log_sender, log_lines) = mpsc::channel();
  let log = LogSink::new(Box::new(Captured(log_sender)), LogLevel::Debug);
  let driver = SyncDriver::new(daemon.config_path(), env);
  let mut runner =
    DaemonRunner::new(core, driver, inbox, log).with_closer(listeners.closer()).with_shutdown_signal(signal);
  let root = WorktreePath::parse(&daemon.dir.path().join("trees")).expect("root");
  let sample = HostBudgetSample {
    kern_num_files_ratio: Permille::new(100).expect("permille"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  };
  let mut ports = Ports {
    github: FakeGitHub::new(),
    orca: FakeOrca::new(),
    git: FakeGitWorktree::new(root),
    host: FakeHostBudget::new(sample),
    notifier: FakeNotifier::new(),
  };
  let exit = {
    let mut host = SlowHost { inner: &mut ports.host, delays, sampled: false };
    let mut github = SlowGitHub { inner: &mut ports.github, delay: delays.github };
    let mut orca = SlowOrca { inner: &mut ports.orca, slowdown: slowdown.clone() };
    let mut notifier = SlowNotifier { inner: &mut ports.notifier, slowdown };
    let mut bundle = PortBundle {
      github: &mut github,
      orca: &mut orca,
      git: &mut ports.git,
      host: &mut host,
      notifier: &mut notifier,
    };
    runner.run(Some(&mut bundle), &FakeClock::new(NOW))
  };
  drop(runner);
  let stopped_in_time = listeners.stop(&ShutdownPlan::within(Duration::from_secs(10)));
  let client = client.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
  let log = String::from_utf8(log_lines.try_iter().flatten().collect()).expect("utf8 log");
  Outcome { exit, client, log, ports, stopped_in_time }
}

pub fn control(endpoints: &Endpoints, id: &str, command: ControlCommand) -> ControlResponse {
  let request = ControlRequest { id: id.to_string(), command };
  ControlClient::new(endpoints.socket.clone()).send(&request).expect("daemon answered")
}

/// `status` を引き、`pred` が真になるまで（最大 10 秒）待つ。
pub fn wait_status(endpoints: &Endpoints, pred: impl Fn(&Value) -> bool) -> Value {
  for _ in 0..100 {
    let status = control(endpoints, "status", ControlCommand::Status { repo: None }).outcome.expect("status");
    if pred(&status) {
      return status;
    }
    thread::sleep(Duration::from_millis(100));
  }
  panic!("status never reached the expected state");
}

pub fn tasks_in(status: &Value, state: &str) -> u64 {
  status["pools"][0]["tasks"][state].as_u64().unwrap_or(0)
}

fn sign(body: &[u8]) -> String {
  let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(SECRET.as_bytes()).expect("key");
  mac.update(body);
  let hex: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
  format!("sha256={hex}")
}

/// 署名した Webhook を実 TCP ループバックで送り、ステータス行を返す。
pub fn post_webhook(addr: SocketAddr, delivery: &str, event: &str, body: &[u8], signed: bool) -> String {
  let signature = if signed { sign(body) } else { "sha256=00".to_string() };
  let mut raw = format!(
    "POST /webhook HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nX-GitHub-Delivery: {delivery}\r\n\
     X-GitHub-Event: {event}\r\nX-Hub-Signature-256: {signature}\r\n\r\n",
    body.len()
  )
  .into_bytes();
  raw.extend_from_slice(body);
  http(addr, &raw)
}

pub fn http(addr: SocketAddr, raw: &[u8]) -> String {
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(Duration::from_secs(15))).expect("timeout");
  stream.write_all(raw).expect("send");
  let mut response = String::new();
  stream.read_to_string(&mut response).expect("read");
  response
}

pub fn metrics_text(addr: SocketAddr) -> String {
  http(addr, b"GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n")
}

pub fn shutdown(endpoints: &Endpoints) {
  endpoints.inbox.send(LoopMessage::Shutdown(ShutdownPlan::start())).expect("loop is alive");
}

/// ループのスレッドが試験へ知らせる印。同じ受け口へ順に届くので、再読込とティックの前後が分かる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
  Reload,
  Tick,
}

/// 標本を採るたび（＝ティックの最初の段）に `Mark::Tick` を送るホスト資源。
pub struct TickedHost {
  pub inner: FakeHostBudget,
  pub marks: Sender<Mark>,
}

impl HostBudgetPort for TickedHost {
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError> {
    let _ = self.marks.send(Mark::Tick);
    self.inner.sample_budget()
  }

  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError> {
    self.inner.probe_activity(worktree)
  }

  fn probe_activities(&mut self, worktrees: &[WorktreePath]) -> ActivityProbe {
    self.inner.probe_activities(worktrees)
  }
}

/// 借りたポートの束に、再読込のたびの `Mark::Reload` と、`SIGHUP` の再着弾（`rearm`。再読込のたびに次を保留する）を足す。
pub struct Traced<'a> {
  pub bundle: PortBundle<'a>,
  pub marks: Sender<Mark>,
  pub rearm: Option<ShutdownSignal>,
}

impl worksteal_runtime::DaemonPorts for Traced<'_> {
  fn bundle(&mut self) -> PortBundle<'_> {
    self.bundle.bundle()
  }

  fn rebuild(
    &self,
    _config: &worksteal_runtime::ValidatedConfig,
  ) -> Result<Option<Self>, worksteal_runtime::ConfigViolation> {
    let _ = self.marks.send(Mark::Reload);
    if let Some(signal) = &self.rearm {
      signal.request_reload();
    }
    Ok(None)
  }
}
