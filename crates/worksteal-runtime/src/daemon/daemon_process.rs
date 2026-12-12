//! `worksteal daemon` の本体：起動の順序 → 単一イベントループ → 停止の順序（設計書 §4.5）。

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use super::{
  DaemonPorts, DaemonRunner, InstanceLock, ListenerSet, LoopMessage, ProductionPorts, ShutdownPlan, ShutdownSignal,
  SignalThread, StartupSequence, SystemClock,
};
use crate::{
  ClockPort, CommitSink, EnvSnapshot, LogEvent, LogLevel, LogRecord, LogSink, ProcessEnv, RuntimeCore, StartupOutcome,
  SyncDriver, ValidatedConfig,
};

/// ループの受け口の容量（制御・`/metrics`・Webhook・シグナルの合計）。満杯なら制御要求は `Busy`。
const INBOX_CAPACITY: usize = 256;

/// 1 回の常駐。終了コードを返す（0 正常停止、2 設定エラー、3 実行環境の異常）。
#[derive(Debug, Clone)]
pub struct DaemonProcess {
  config_path: PathBuf,
  dry_run: bool,
}

/// 起動を終えて回す部品。
struct Running {
  listeners: ListenerSet,
  signals: SignalThread,
  lock: InstanceLock,
  inbox: Receiver<LoopMessage>,
  shutdown: ShutdownSignal,
  dry_run: bool,
}

impl DaemonProcess {
  /// `--config <path>` と `--dry-run` から作る（設定の `daemon.dry_run: true` でも dry-run になる）。
  pub fn new(config_path: &Path, dry_run: bool) -> Self {
    Self { config_path: config_path.to_path_buf(), dry_run }
  }

  /// 起動して停止まで回す。起動の失敗は構造化ログ（`StartupFailed` と固定の `code`）に出し、その終了コードを返す。
  pub fn run(&self) -> u8 {
    let clock = SystemClock;
    let mut log = LogSink::stderr(LogLevel::Info);
    log.emit(&LogRecord::new(clock.now_millis(), LogEvent::DaemonStarting));
    match self.start(&mut log) {
      | Ok(code) => code,
      | Err(outcome) => {
        for record in outcome.log_records(clock.now_millis()) {
          log.emit(&record);
        }
        outcome.exit_code()
      },
    }
  }

  fn start(&self, log: &mut LogSink) -> Result<u8, StartupOutcome> {
    let config = StartupOutcome::validate_config(&self.config_path, &ProcessEnv)?;
    if !(self.dry_run || config.daemon().dry_run) && StartupSequence::metrics_non_loopback(&config) {
      log.emit(&LogRecord::new(SystemClock.now_millis(), LogEvent::MetricsNonLoopback));
    }
    let (config, dry_run) = StartupSequence::admit(config, self.dry_run)?;
    log.set_level(config.daemon().log_level);
    let socket = StartupSequence::socket_path(&config, dry_run)?;
    let lock = StartupSequence::lock(&socket)?;
    let driver = SyncDriver::new(self.config_path.clone(), EnvSnapshot::of_process());
    if dry_run {
      let core = StartupSequence::open_dry_run(config.clone())?;
      let running = listen(&config, &socket, lock, true)?;
      return Ok(serve(core, driver, None::<&mut ProductionPorts>, running));
    }
    start_production(&config, &socket, lock, driver)
  }
}

/// 本番の起動の後半：SQLite（スキーマ指紋）→ ポートの組み立て（`orca run-current`）→ Run の照合（REV46-006）→
/// hydrate・`WellFormed` → 受信口の bind。
fn start_production(
  config: &ValidatedConfig,
  socket: &crate::SocketPath,
  lock: InstanceLock,
  driver: SyncDriver,
) -> Result<u8, StartupOutcome> {
  let mut store = StartupOutcome::open_database(config)?;
  let mut ports = ProductionPorts::assemble(config, socket)
    .map_err(|why| StartupOutcome::runtime_failure("ports_unavailable", why, true))?;
  StartupSequence::bind_orca_run(&mut store, ports.orca_run_id())?;
  let core = StartupSequence::hydrate(config.clone(), store)?;
  let running = listen(config, socket, lock, false)?;
  Ok(serve(core, driver, Some(&mut ports), running))
}

/// シグナルのスレッドを起こしてから受信口を bind する。bind に失敗したらシグナルのスレッドも回収して返す
/// （起動済みの受信口は `bind` が止める。REV46-008）。bind した受信口は停止の印に登録し、停止のシグナルを受けた
/// 時点で、ループの再開を待たずにシグナルのスレッドが新規受付を閉じる。
fn listen(
  config: &ValidatedConfig,
  socket: &crate::SocketPath,
  lock: InstanceLock,
  dry_run: bool,
) -> Result<Running, StartupOutcome> {
  let (inbox_sender, inbox) = mpsc::sync_channel(INBOX_CAPACITY);
  let shutdown = ShutdownSignal::new();
  let signals = SignalThread::spawn(inbox_sender.clone(), config.daemon().mode, shutdown.clone())
    .map_err(|_| StartupOutcome::runtime_failure("signals_unavailable", "signal handlers cannot be installed", true))?;
  let secret = StartupSequence::webhook_secret(config);
  match StartupSequence::bind(config, socket, &inbox_sender, dry_run, secret) {
    | Ok(listeners) => {
      shutdown.attach_closer(listeners.closer());
      Ok(Running { listeners, signals, lock, inbox, shutdown, dry_run })
    },
    | Err(outcome) => {
      signals.stop();
      Err(outcome)
    },
  }
}

/// ループを回し、停止の順序を踏む。停止の期限（25 秒）はシグナルを受けた時刻から数え、受けた時点で受信口の
/// 新規受付を閉じる。ループは実行中の外部コマンド 1 回と実行済みの結果の確定だけを終えて抜け、次の段・配送・
/// 起動命令の未開始の段は始めない（実行中の 1 回は孤立ワーカーを作らないよう止めないので、それが長ければ期限を
/// 超えうる。単一同期サブプロセス境界、RR46-003。launchd の `ExitTimeOut` 90 秒は、副作用のある `orca`・`git` の
/// 最悪値より長い。読み取りだけの `gh` は超えうるが孤立ワーカーは作らない。REV47-008）。
/// 残りの時間で受信口の終了を待ち、ソケットを掃除し、ロックを解放する。配送はループのスレッドで同期に行うので、
/// 抜けた時点で配送中の効果は残っていない。
fn serve<S: CommitSink, P: DaemonPorts>(
  core: RuntimeCore<S>,
  driver: SyncDriver,
  ports: Option<&mut P>,
  running: Running,
) -> u8 {
  let clock = SystemClock;
  let level = core.view().config().daemon().log_level;
  let Running { listeners, signals, lock, inbox, shutdown, dry_run } = running;
  let mut runner = DaemonRunner::new(core, driver, inbox, LogSink::stderr(level), dry_run)
    .with_closer(listeners.closer())
    .with_shutdown_signal(shutdown);
  let exit = runner.run(ports, &clock);
  let plan = runner.shutdown_plan().unwrap_or_else(ShutdownPlan::start);
  drop(runner);
  signals.stop();
  let mut log = LogSink::stderr(level);
  if !listeners.stop(&plan) {
    log.emit(&LogRecord::new(clock.now_millis(), LogEvent::ShutdownTimedOut));
  }
  drop(lock);
  log.emit(&LogRecord::new(clock.now_millis(), LogEvent::ShutdownComplete));
  exit.exit_code()
}
