//! `worksteal daemon` の本体：起動の順序 → 単一イベントループ → 停止の順序（設計書 §4.5）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use super::{
  DaemonPorts, DaemonRunner, DatabasePresence, InstanceLock, ListenerSet, LoopMessage, ObserveAdapters,
  ProductionPorts, ShutdownPlan, ShutdownSignal, SignalThread, StartupSequence, SystemClock,
};
use crate::{
  ClockPort, CommitSink, DaemonEffects, DryRunSink, EnvSnapshot, LogEvent, LogLevel, LogRecord, LogSink, ProcessEnv,
  RuntimeCore, StartupOutcome, SyncDriver, ValidatedConfig,
};

/// ループの受け口の容量（制御・`/metrics`・Webhook・シグナルの合計）。満杯なら制御要求は `Busy`。
const INBOX_CAPACITY: usize = 256;

/// 1 回の常駐。終了コードを返す（0 正常停止、2 設定エラー、3 実行環境の異常）。
#[derive(Debug, Clone)]
pub struct DaemonProcess {
  config_path: PathBuf,
  effects: DaemonEffects,
}

/// 起動を終えて回す部品。
struct Running {
  listeners: ListenerSet,
  signals: SignalThread,
  lock: InstanceLock,
  inbox: Receiver<LoopMessage>,
  shutdown: ShutdownSignal,
}

impl DaemonProcess {
  /// `--config <path>` と CLI の段階（`--observe`・`--dry-run`。無ければ `Production`）から作る。実効の段階は設定の
  /// `daemon.effects` との厳しい方。
  pub fn new(config_path: &Path, effects: DaemonEffects) -> Self {
    Self { config_path: config_path.to_path_buf(), effects }
  }

  /// 起動して停止まで回す。起動の失敗は構造化ログ（`StartupFailed` と固定の `code`）に出し、その終了コードを返す。
  pub fn run(&self) -> u8 {
    self.run_with_writer(&mut std::io::stderr())
  }

  /// 起動・運転・停止の構造化ログを呼び手の出力先に書く。
  pub fn run_with_writer(&self, writer: &mut dyn Write) -> u8 {
    let clock = SystemClock;
    let mut log = LogSink::from_writer(writer, LogLevel::Info);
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

  fn start<W: Write>(&self, log: &mut LogSink<W>) -> Result<u8, StartupOutcome> {
    let config = StartupOutcome::validate_config(&self.config_path, &ProcessEnv)?;
    let listens = self.effects.stricter(config.daemon().effects) != DaemonEffects::DryRun;
    if listens && StartupSequence::metrics_non_loopback(&config) {
      log.emit(&LogRecord::new(SystemClock.now_millis(), LogEvent::MetricsNonLoopback));
    }
    let (config, effects) = StartupSequence::admit(config, self.effects)?;
    log.set_level(config.daemon().log_level);
    let socket = StartupSequence::socket_path(&config, effects)?;
    let lock = StartupSequence::lock(&socket)?;
    let driver = SyncDriver::new(self.config_path.clone(), EnvSnapshot::of_process());
    match effects {
      | DaemonEffects::Production => start_production(&config, &socket, lock, driver, log),
      | DaemonEffects::Observe => {
        let core = open_planning(&config, log)?;
        let mut adapters = ObserveAdapters::assemble(&config)
          .map_err(|why| StartupOutcome::runtime_failure("ports_unavailable", why, false))?;
        let running = listen(&config, &socket, lock, effects)?;
        Ok(serve(core, driver, Loop::<ProductionPorts>::Observe(&mut adapters), running, log))
      },
      | DaemonEffects::DryRun => {
        let core = open_planning(&config, log)?;
        let running = listen(&config, &socket, lock, effects)?;
        Ok(serve(core, driver, Loop::<ProductionPorts>::DryRun, running, log))
      },
    }
  }
}

/// `serve` に渡すループの形。
enum Loop<'p, P> {
  DryRun,
  Observe(&'p mut ObserveAdapters),
  Production(&'p mut P),
}

/// 計画の核を組む。DB がまだ無ければ `database_absent` を出して空の初期状態から始める（DB は作らない）。
fn open_planning(
  config: &ValidatedConfig,
  log: &mut LogSink<impl Write>,
) -> Result<RuntimeCore<DryRunSink>, StartupOutcome> {
  let (core, presence) = StartupSequence::open_planning(config.clone())?;
  if presence == DatabasePresence::Absent {
    log.emit(&LogRecord::new(SystemClock.now_millis(), LogEvent::DatabaseAbsent));
  }
  Ok(core)
}

/// 本番の起動の後半：SQLite（スキーマ指紋）→ ポートの組み立て（`orca run-current`）→ Run の照合（REV46-006）→
/// hydrate・`WellFormed` → 受信口の bind。
fn start_production(
  config: &ValidatedConfig,
  socket: &crate::SocketPath,
  lock: InstanceLock,
  driver: SyncDriver,
  log: &mut LogSink<impl Write>,
) -> Result<u8, StartupOutcome> {
  let mut store = StartupOutcome::open_database(config)?;
  let mut ports = ProductionPorts::assemble(config, socket)
    .map_err(|why| StartupOutcome::runtime_failure("ports_unavailable", why, true))?;
  StartupSequence::bind_orca_run(&mut store, ports.orca_run_id())?;
  let core = StartupSequence::hydrate(config.clone(), store)?;
  let running = listen(config, socket, lock, DaemonEffects::Production)?;
  Ok(serve(core, driver, Loop::Production(&mut ports), running, log))
}

/// シグナルのスレッドを起こしてから受信口を bind する。bind に失敗したらシグナルのスレッドも回収して返す
/// （起動済みの受信口は `bind` が止める。REV46-008）。bind した受信口は停止の印に登録し、停止のシグナルを受けた
/// 時点で、ループの再開を待たずにシグナルのスレッドが新規受付を閉じる。
fn listen(
  config: &ValidatedConfig,
  socket: &crate::SocketPath,
  lock: InstanceLock,
  effects: DaemonEffects,
) -> Result<Running, StartupOutcome> {
  let (inbox_sender, inbox) = mpsc::sync_channel(INBOX_CAPACITY);
  let shutdown = ShutdownSignal::new();
  let signals = SignalThread::spawn(inbox_sender.clone(), config.daemon().mode, shutdown.clone())
    .map_err(|_| StartupOutcome::runtime_failure("signals_unavailable", "signal handlers cannot be installed", true))?;
  let secret = StartupSequence::webhook_secret(config);
  match StartupSequence::bind(config, socket, &inbox_sender, effects, secret) {
    | Ok(listeners) => {
      shutdown.attach_closer(listeners.closer());
      Ok(Running { listeners, signals, lock, inbox, shutdown })
    },
    | Err(outcome) => {
      signals.stop();
      Err(outcome)
    },
  }
}

/// ループを回し、停止の順序を踏む。停止の期限（25 秒）はシグナルを受けた時刻から数え、受けた時点で受信口の
/// 新規受付を閉じる。起動操作を開始した場合はゲート記録と SQLite の確定まで済ませる。
/// 残りの時間で受信口の終了を待ち、ソケットを掃除し、ロックを解放する。配送はループのスレッドで同期に行うので、
/// 抜けた時点で配送中の効果は残っていない。
fn serve<S: CommitSink, P: DaemonPorts>(
  core: RuntimeCore<S>,
  driver: SyncDriver,
  ports: Loop<'_, P>,
  running: Running,
  log: &mut LogSink<impl Write>,
) -> u8 {
  let clock = SystemClock;
  let Running { listeners, signals, lock, inbox, shutdown } = running;
  let mut runner = DaemonRunner::new(core, driver, inbox, log.reborrow())
    .with_closer(listeners.closer())
    .with_shutdown_signal(shutdown);
  let exit = match ports {
    | Loop::DryRun => runner.run(None::<&mut P>, &clock),
    | Loop::Observe(adapters) => runner.run_observing(adapters, &clock),
    | Loop::Production(owner) => runner.run(Some(owner), &clock),
  };
  let plan = runner.shutdown_plan().unwrap_or_else(ShutdownPlan::start);
  drop(runner);
  signals.stop();
  if !listeners.stop(&plan) {
    log.emit(&LogRecord::new(clock.now_millis(), LogEvent::ShutdownTimedOut));
  }
  drop(lock);
  log.emit(&LogRecord::new(clock.now_millis(), LogEvent::ShutdownComplete));
  exit.exit_code()
}
