//! `worksteal daemon` の本体：起動の順序 → 単一イベントループ → 停止の順序（設計書 §4.5）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use super::{
  DaemonRunner, InstanceLock, ListenerSet, LoopMessage, ProductionPorts, ShutdownPlan, SignalThread, StartupSequence,
  SystemClock,
};
use crate::{
  ClockPort, CommitSink, EnvSnapshot, LogEvent, LogLevel, LogRecord, LogSink, PortBundle, ProcessEnv, RuntimeCore,
  StartupOutcome, SyncDriver, ValidatedConfig,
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
}

impl DaemonProcess {
  /// `--config <path>` と `--dry-run` から作る。
  pub fn new(config_path: &Path, dry_run: bool) -> Self {
    Self { config_path: config_path.to_path_buf(), dry_run }
  }

  /// 起動して停止まで回す。起動の失敗は標準エラーへ固定の理由を書き、その終了コードを返す。
  pub fn run(&self) -> u8 {
    let clock = SystemClock;
    let mut log = LogSink::stderr(LogLevel::Info);
    log.emit(&LogRecord::new(clock.now_millis(), LogEvent::DaemonStarting));
    match self.start(&mut log) {
      | Ok(code) => code,
      | Err(outcome) => {
        let mut record = LogRecord::new(clock.now_millis(), LogEvent::StartupFailed);
        record.code = Some(if outcome.exit_code() == 2 { "config" } else { "runtime" });
        log.emit(&record);
        let _ = std::io::stderr().write_all(outcome.stderr().as_bytes());
        outcome.exit_code()
      },
    }
  }

  fn start(&self, log: &mut LogSink) -> Result<u8, StartupOutcome> {
    let config = StartupSequence::validate(&self.config_path, &ProcessEnv, self.dry_run)?;
    log.set_level(config.daemon().log_level);
    let socket = StartupSequence::socket_path(&config)?;
    let lock = StartupSequence::lock(&socket)?;
    let driver = SyncDriver::new(self.config_path.clone(), EnvSnapshot::of_process());
    if self.dry_run {
      let core = StartupSequence::open_dry_run(config.clone())?;
      let running = self.listen(&config, &socket, lock)?;
      return Ok(serve(core, driver, None, running, true));
    }
    let core = StartupSequence::open_store(config.clone())?;
    let mut ports =
      ProductionPorts::assemble(&config, &socket).map_err(|why| StartupOutcome::runtime_failure(why, true))?;
    let running = self.listen(&config, &socket, lock)?;
    Ok(serve(core, driver, Some(ports.bundle()), running, false))
  }

  fn listen(
    &self,
    config: &ValidatedConfig,
    socket: &crate::SocketPath,
    lock: InstanceLock,
  ) -> Result<Running, StartupOutcome> {
    let (inbox_sender, inbox) = mpsc::sync_channel(INBOX_CAPACITY);
    let signals = SignalThread::spawn(inbox_sender.clone())
      .map_err(|_| StartupOutcome::runtime_failure("signal handlers cannot be installed", true))?;
    let secret = StartupSequence::webhook_secret(config);
    let listeners = StartupSequence::bind(config, socket, &inbox_sender, self.dry_run, secret)?;
    Ok(Running { listeners, signals, lock, inbox })
  }
}

/// ループを回し、停止の順序（受付停止 → 受信口の終了を最大 25 秒待つ → ソケット掃除 → ロック解放）を踏む。
/// 配送はループのスレッドで同期に行うので、ループを抜けた時点で配送中の効果は残っていない。
fn serve<S: CommitSink>(
  core: RuntimeCore<S>,
  driver: SyncDriver,
  ports: Option<PortBundle<'_>>,
  running: Running,
  dry_run: bool,
) -> u8 {
  let clock = SystemClock;
  let level = core.view().config().daemon().log_level;
  let Running { listeners, signals, lock, inbox } = running;
  let mut runner = DaemonRunner::new(core, driver, inbox, LogSink::stderr(level), dry_run);
  let mut ports = ports;
  let exit = runner.run(&mut ports, &clock);
  drop(runner);
  let plan = ShutdownPlan::start();
  signals.stop();
  let mut log = LogSink::stderr(level);
  if !listeners.stop(&plan) {
    log.emit(&LogRecord::new(clock.now_millis(), LogEvent::ShutdownTimedOut));
  }
  drop(lock);
  log.emit(&LogRecord::new(clock.now_millis(), LogEvent::ShutdownComplete));
  exit.exit_code()
}
