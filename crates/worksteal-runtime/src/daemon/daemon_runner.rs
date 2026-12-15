//! 単一イベントループ：受信口・シグナル・タイマーの入力を順に核へ通し、ポート要求を同じスレッドで実行する。

use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use worksteal_domain::{TaskState, TimestampSecs};

use super::control_route::{response, status, to_inputs};
use super::{DaemonExit, DaemonPorts, ListenerCloser, LoopMessage, ObserveAdapters, ShutdownPlan, ShutdownSignal};
use crate::sync_driver::DriveCheck;
use crate::{
  ActivityProbe, ClockPort, CommitSink, ConfigInput, ControlErrorCode, ControlReply, ControlRequest, ControlResponse,
  DispatchRecord, DriveReport, HeartbeatInput, LogEvent, LogRecord, LogSink, MetricsSnapshot, ObservationInput,
  ObservationPorts, OrcaStatusSample, PlannedOperation, PortBundle, PortError, PortErrorKind, PortFailure, PortRequest,
  RepoId, RuntimeCore, RuntimeEnvelope, RuntimeInput, RuntimeView, SyncDriver, TimerInput, ValidatedConfig,
  render_prometheus,
};

/// 保持期限の刈り込みの間隔。
const MAINTENANCE_EVERY_SECS: u64 = 3_600;
/// タイマーで流す周期処理（順序どおり）。
const TICK_TIMERS: [TimerInput; 4] =
  [TimerInput::CooldownSweep, TimerInput::StalePrSweep, TimerInput::OutboxDue, TimerInput::ScheduleRound];
/// ティックの段の間で停止を確かめるときに取り置く入力の上限（受け口の容量と同じ）。
const HELD_LIMIT: usize = 256;

/// デーモン側で数える計数（受信口・ポーラー・ホスト資源の観測。核は知らない）。
#[derive(Debug, Default)]
struct ShellTally {
  webhook_results: BTreeMap<&'static str, u64>,
  poll_failures: BTreeMap<(String, &'static str), u64>,
  sample_failures: BTreeMap<&'static str, u64>,
  rate_limit_remaining: Option<u64>,
}

impl ShellTally {
  fn merge_into(&self, snapshot: &mut MetricsSnapshot) {
    for (result, value) in &self.webhook_results {
      *snapshot.webhook_requests.entry(result).or_insert(0) += value;
    }
    snapshot.github_poll_failures.extend(self.poll_failures.iter().map(|(k, v)| (k.clone(), *v)));
    snapshot.host_sample_failures.extend(self.sample_failures.iter().map(|(k, v)| (*k, *v)));
    snapshot.github_rate_limit_remaining = self.rate_limit_remaining;
  }
}

fn bump<K: Ord>(map: &mut BTreeMap<K, u64>, key: K) {
  let slot = map.entry(key).or_insert(0);
  *slot = slot.saturating_add(1);
}

/// ループに貸すポート。観測モードは読み取りのアダプタだけを持ち、要求を配送する口（`PortBundle`）を持たない。
enum LoopPorts<'p, P> {
  /// dry-run：ポートなし。
  None,
  /// 観測モード：GitHub・ホスト資源・Orca ワーカーの状態の読み手だけ。
  Observe(&'p mut ObserveAdapters),
  /// 本番：5 ポート。
  Production(&'p mut P),
}

/// 1 回のティックで使うポート。
enum Stage<'s, 'b> {
  Production(&'s mut PortBundle<'b>),
  Observe(&'s mut ObservationPorts<'b>),
}

impl Stage<'_, '_> {
  fn observation(&mut self) -> ObservationPorts<'_> {
    match self {
      | Self::Production(bundle) => bundle.observation(),
      | Self::Observe(ports) => {
        ObservationPorts { github: &mut *ports.github, host: &mut *ports.host, orca: &mut *ports.orca }
      },
    }
  }
}

/// ループの続け方。
enum Flow {
  Continue,
  Stop(DaemonExit),
}

/// 核が 1 入力（制御要求ならその入力の列）を確定した結果。出た要求（配送など）はまだ実行していない。
struct Handled {
  replies: Vec<ControlReply>,
  requests: Vec<PortRequest>,
  flow: Flow,
}

/// ループの受け口。ティックの段の間で停止の要求を確かめ（REV46-004）、ほかの入力は順番を保って取り置く。
/// 停止の要求は共有の印（`signal`）でも受け、受け口が詰まっていても原子的な読み取り 1 回で気づく（RR46-010）。
struct Inbox {
  receiver: Receiver<LoopMessage>,
  held: VecDeque<LoopMessage>,
  shutdown: Option<ShutdownPlan>,
  signal: ShutdownSignal,
  closer: Option<ListenerCloser>,
}

impl Inbox {
  fn next(&mut self, wait: Duration) -> Result<LoopMessage, RecvTimeoutError> {
    match self.held.pop_front() {
      | Some(message) => Ok(message),
      | None => self.receiver.recv_timeout(wait),
    }
  }

  /// 停止の要求を受けていれば真。
  fn stop_requested(&mut self) -> bool {
    if self.signalled() {
      return true;
    }
    while self.shutdown.is_none() && self.held.len() < HELD_LIMIT {
      match self.receiver.try_recv() {
        | Ok(LoopMessage::Shutdown(plan)) => self.begin_shutdown(plan),
        | Ok(message) => self.held.push_back(message),
        | Err(_) => break,
      }
    }
    self.shutdown.is_some()
  }

  /// 準備中に届いた変更を先に処理できるよう、この配送の認可を次回へ延期する。
  fn drive_check(&mut self, check: DriveCheck) -> bool {
    if self.stop_requested() {
      return true;
    }
    matches!(check, DriveCheck::AuthorizationPending)
      && (self.signal.reload_pending()
        || self.held.len() == HELD_LIMIT
        || self.held.iter().any(|m| match m {
          | LoopMessage::Control { request, .. } => !request.command.is_read_only(),
          | LoopMessage::Webhook(_) => true,
          | _ => false,
        }))
  }

  /// 共有の印を見て、立っていれば停止を始める。受け口は読まない。
  fn signalled(&mut self) -> bool {
    if let Some(plan) = self.signal.plan() {
      self.begin_shutdown(plan);
    }
    self.shutdown.is_some()
  }

  /// 停止の期限を受けた時刻から始め、まず受信口の新規受付を閉じる。印にも同じ期限を立てる（最初の要求の期限を保つ）。
  fn begin_shutdown(&mut self, plan: ShutdownPlan) {
    if self.shutdown.is_some() {
      return;
    }
    self.shutdown = Some(self.signal.raise(plan));
    if let Some(closer) = &self.closer {
      closer.close();
    }
  }
}

/// 単一イベントループ。計画の核（`S::EMITS_REQUESTS` が偽）は状態を変える制御要求に `DryRun` を返す。dry-run（ポート
/// なし）は標本採りとポーリングをせず、観測モードは読み取りのポートだけで標本採りとポーリングをする。
pub struct DaemonRunner<S: CommitSink, W = Box<dyn std::io::Write + Send>> {
  core: RuntimeCore<S>,
  driver: SyncDriver,
  inbox: Inbox,
  log: LogSink<W>,
  tally: ShellTally,
  /// リポジトリごとに直前に info で出した計画の要約（同じ計画の繰り返しは debug に落とす）。
  last_plans: BTreeMap<Option<RepoId>, serde_json::Value>,
  next_poll: TimestampSecs,
  next_maintenance: TimestampSecs,
  /// 前の回りで `SIGHUP` の再読込をしたか（次の回りは受け口へ譲る）。
  reloaded_last_turn: bool,
}

impl<S: CommitSink, W: std::io::Write> DaemonRunner<S, W> {
  /// ループを組む。
  pub fn new(core: RuntimeCore<S>, driver: SyncDriver, inbox: Receiver<LoopMessage>, log: LogSink<W>) -> Self {
    Self {
      core,
      driver,
      inbox: Inbox {
        receiver: inbox,
        held: VecDeque::new(),
        shutdown: None,
        signal: ShutdownSignal::new(),
        closer: None,
      },
      log,
      tally: ShellTally::default(),
      last_plans: BTreeMap::new(),
      next_poll: TimestampSecs::new(0),
      next_maintenance: TimestampSecs::new(0),
      reloaded_last_turn: false,
    }
  }

  /// 停止の要求を受けたら閉じる受信口。
  #[must_use]
  pub fn with_closer(mut self, closer: ListenerCloser) -> Self {
    self.inbox.closer = Some(closer);
    self
  }

  /// シグナルのスレッドと共有する停止の印。
  #[must_use]
  pub fn with_shutdown_signal(mut self, signal: ShutdownSignal) -> Self {
    self.inbox.signal = signal;
    self
  }

  /// 核（試験の検査用）。
  pub const fn core(&self) -> &RuntimeCore<S> {
    &self.core
  }

  /// 受けた停止の要求の期限（停止の順序の残りはこの期限の中で行う）。
  pub const fn shutdown_plan(&self) -> Option<ShutdownPlan> {
    self.inbox.shutdown
  }

  /// `Restarted` を流してから、停止の要求か核の失敗までループする。周期処理は `daemon.tick_interval_sec` ごと。
  pub fn run<P: DaemonPorts>(&mut self, ports: Option<&mut P>, clock: &dyn ClockPort) -> DaemonExit {
    let ports = match ports {
      | Some(owner) => LoopPorts::Production(owner),
      | None => LoopPorts::None,
    };
    self.run_loop(ports, clock)
  }

  /// 観測モードで回す：読み取りのポートだけで標本採りとポーリングをする（要求を配送する口を持たない）。
  pub fn run_observing(&mut self, adapters: &mut ObserveAdapters, clock: &dyn ClockPort) -> DaemonExit {
    self.run_loop::<PortBundle<'_>>(LoopPorts::Observe(adapters), clock)
  }

  fn run_loop<P: DaemonPorts>(&mut self, mut ports: LoopPorts<'_, P>, clock: &dyn ClockPort) -> DaemonExit {
    if let Flow::Stop(exit) = self.input(&mut ports, clock, RuntimeInput::Restarted).1 {
      return exit;
    }
    self.emit(clock, LogEvent::DaemonReady);
    let mut next_tick = Instant::now();
    loop {
      if let Flow::Stop(exit) = self.turn(&mut ports, clock, &mut next_tick) {
        return exit;
      }
    }
  }

  /// 1 回り。停止の要求があれば止める。ティックの期限が過ぎていれば、受け口に入力や保留中の再読込が続いていても
  /// 必ず先に 1 回ティックを回す（N4）。次の期限はティックを終えた時刻から数える（外部コマンドが遅くティックが
  /// 周期より長引いても、ティックの間に受け口の入力を処理する時間を必ず空ける）。`SIGHUP` が途切れず届いても、
  /// 再読込の次の回りは受け口へ譲る（待たずに 1 件だけ読む）ので、積まれた入力は飢えない。
  fn turn<P: DaemonPorts>(
    &mut self,
    ports: &mut LoopPorts<'_, P>,
    clock: &dyn ClockPort,
    next_tick: &mut Instant,
  ) -> Flow {
    if self.inbox.signalled() {
      self.emit(clock, LogEvent::ShutdownRequested);
      return Flow::Stop(DaemonExit::Stopped);
    }
    let now = Instant::now();
    if now >= *next_tick {
      let flow = self.tick(ports, clock);
      let ended = Instant::now();
      *next_tick = ended.checked_add(self.tick_interval()).unwrap_or(ended);
      return flow;
    }
    let yielding = std::mem::take(&mut self.reloaded_last_turn);
    if !yielding && self.inbox.signal.take_reload() {
      self.reloaded_last_turn = true;
      if matches!(ports, LoopPorts::Observe(_)) {
        self.emit(clock, LogEvent::ObserveReloadRejected);
        return Flow::Continue;
      }
      let handled = self.reload(ports, clock);
      return self.deliver(ports, clock, handled.requests, handled.flow);
    }
    let wait = if yielding { Duration::ZERO } else { next_tick.saturating_duration_since(now) };
    match self.inbox.next(wait) {
      | Ok(message) => self.on_message(message, ports, clock),
      | Err(RecvTimeoutError::Timeout) => Flow::Continue,
      | Err(RecvTimeoutError::Disconnected) => Flow::Stop(DaemonExit::Stopped),
    }
  }

  fn tick_interval(&self) -> Duration {
    Duration::from_secs(self.core.view().config().daemon().tick_interval_sec.get().max(1))
  }

  fn emit(&mut self, clock: &dyn ClockPort, event: LogEvent) {
    self.log.emit(&LogRecord::new(clock.now_millis(), event));
  }

  /// 1 入力を要求がなくなるまで処理する。確定の失敗はログに残して止める。
  fn input<P: DaemonPorts>(
    &mut self,
    ports: &mut LoopPorts<'_, P>,
    clock: &dyn ClockPort,
    input: RuntimeInput,
  ) -> (Vec<ControlReply>, Flow) {
    let handled = self.handle(clock, input);
    let flow = self.deliver(ports, clock, handled.requests, handled.flow);
    (handled.replies, flow)
  }

  /// 核に 1 入力を確定させるだけで、出た要求は実行しない（応答は SQLite の確定の時点で決まる。RR46-001）。
  fn handle(&mut self, clock: &dyn ClockPort, input: RuntimeInput) -> Handled {
    let now = clock.now_secs();
    let outputs = self.core.handle(RuntimeEnvelope { now, input });
    for planned in self.core.drain_planned() {
      self.log_planned(clock, &planned);
    }
    if outputs.fatal.is_some() {
      self.emit(clock, LogEvent::FatalStop);
      return Handled { replies: outputs.replies, requests: Vec::new(), flow: Flow::Stop(DaemonExit::Fatal) };
    }
    Handled { replies: outputs.replies, requests: outputs.requests, flow: Flow::Continue }
  }

  /// `handle` が出した要求を、停止の要求を確かめながら実行する（`flow` が止める流れなら実行しない）。
  fn deliver<P: DaemonPorts>(
    &mut self,
    ports: &mut LoopPorts<'_, P>,
    clock: &dyn ClockPort,
    requests: Vec<PortRequest>,
    flow: Flow,
  ) -> Flow {
    if matches!(flow, Flow::Stop(_)) || requests.is_empty() {
      return flow;
    }
    let LoopPorts::Production(owner) = ports else { return self.fatal_without_ports(clock) };
    let inbox = &mut self.inbox;
    let report = self.driver.run_requests(
      &mut self.core,
      &mut owner.bundle(),
      clock,
      requests,
      &mut |check| inbox.drive_check(check),
      DriveReport::default(),
    );
    self.settle(clock, &report)
  }

  /// 計画の核は要求を出さないので、配送する口の無いループに要求が来たら核の不整合として止める。
  fn fatal_without_ports(&mut self, clock: &dyn ClockPort) -> Flow {
    self.emit(clock, LogEvent::FatalStop);
    Flow::Stop(DaemonExit::Fatal)
  }

  /// 計画を構造化ログに出す。判定を含み、そのリポジトリで直前に出した計画と違うものだけ info、ほかは debug。
  fn log_planned(&mut self, clock: &dyn ClockPort, planned: &PlannedOperation) {
    let summary = planned.summary();
    let repeated = self.last_plans.get(&planned.repo) == Some(&summary);
    let event = if planned.has_decisions() && !repeated {
      self.last_plans.insert(planned.repo.clone(), summary.clone());
      LogEvent::PlannedOperation
    } else {
      LogEvent::PlannedOperationQuiet
    };
    let mut record = LogRecord::new(clock.now_millis(), event);
    record.repo = planned.repo.clone();
    record.commit = Some(planned.commit);
    record.plan = Some(summary);
    self.log.emit(&record);
  }

  /// 要求を実行する前ごとに停止の要求を確かめながら駆動し、配送の失敗をログに出す。観測モードは要求を配送する口を
  /// 持たない（計画の核は要求を出さない）。
  fn drive_one(&mut self, stage: &mut Stage<'_, '_>, clock: &dyn ClockPort, input: RuntimeInput) -> Flow {
    let handled = self.handle(clock, input);
    if let Flow::Stop(exit) = handled.flow {
      return Flow::Stop(exit);
    }
    let Stage::Production(ports) = stage else {
      return if handled.requests.is_empty() { Flow::Continue } else { self.fatal_without_ports(clock) };
    };
    let inbox = &mut self.inbox;
    let report = self.driver.run_requests(
      &mut self.core,
      ports,
      clock,
      handled.requests,
      &mut |check| inbox.drive_check(check),
      DriveReport { steps: 1, ..DriveReport::default() },
    );
    self.settle(clock, &report)
  }

  fn settle(&mut self, clock: &dyn ClockPort, report: &DriveReport) -> Flow {
    for failure in &report.failures {
      self.log_failure(clock, failure);
    }
    if report.fatal.is_some() {
      self.emit(clock, LogEvent::FatalStop);
      return Flow::Stop(DaemonExit::Fatal);
    }
    Flow::Continue
  }

  fn log_failure(&mut self, clock: &dyn ClockPort, failure: &PortFailure) {
    let mut record = LogRecord::new(clock.now_millis(), LogEvent::PortFailed).with_port(failure.port);
    record.code = Some(kind_name(failure.kind));
    record.task = failure.task.clone();
    record.epoch = failure.epoch;
    record.duration_ms = Some(failure.duration_ms);
    self.log.emit(&record);
  }

  fn on_message<P: DaemonPorts>(
    &mut self,
    message: LoopMessage,
    ports: &mut LoopPorts<'_, P>,
    clock: &dyn ClockPort,
  ) -> Flow {
    match message {
      | LoopMessage::Control { request, reply, ticket } => {
        if !ticket.claim() {
          return Flow::Continue;
        }
        let (answer, handled) = self.control(request, clock, ports);
        let _ = reply.try_send(answer);
        self.deliver(ports, clock, handled.requests, handled.flow)
      },
      | LoopMessage::Metrics { reply } => self.metrics(&reply, clock),
      | LoopMessage::Webhook(delivery) => {
        self.input(ports, clock, RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery))).1
      },
      | LoopMessage::WebhookResult(result) => {
        bump(&mut self.tally.webhook_results, result);
        Flow::Continue
      },
      | LoopMessage::ListenerFailed(name) => self.note(clock, LogEvent::ListenerFailed, name),
      | LoopMessage::SignalReceived(name) => self.note(clock, LogEvent::SignalReceived, name),
      | LoopMessage::Shutdown(plan) => {
        self.inbox.begin_shutdown(plan);
        Flow::Continue
      },
    }
  }

  fn note(&mut self, clock: &dyn ClockPort, event: LogEvent, name: &'static str) -> Flow {
    let record = LogRecord::new(clock.now_millis(), event);
    let record = if event == LogEvent::SignalReceived { record.with_code(name) } else { record.with_port(name) };
    self.log.emit(&record);
    Flow::Continue
  }

  /// `/metrics` を描く。核の状態を読むだけで、核へ入力を通さない（期限を迎えた配送を起こさず、遅い配送で描画を
  /// 待たせない）。核が数値を組めなければ（DB の一時的な失敗など）応答せず、受信口が 503 を返す（REV46-011）。
  fn metrics(&mut self, reply: &std::sync::mpsc::SyncSender<String>, clock: &dyn ClockPort) -> Flow {
    match self.core.metrics_snapshot() {
      | Ok(mut snapshot) => {
        self.tally.merge_into(&mut snapshot);
        let _ = reply.try_send(render_prometheus(&snapshot));
      },
      | Err(_) => {
        let record = LogRecord::new(clock.now_millis(), LogEvent::PortFailed).with_port("store");
        self.log.emit(&record.with_code("metrics_unavailable"));
      },
    }
    Flow::Continue
  }

  /// 再読込。設定ファイルを 1 回だけ読み、本番のポートをその内容から先に組み直す。組めなければ核へは
  /// `ConfigReadFailed` として渡し、設定とポートを両方とも現行のまま保つ。核が適用したときだけポートを差し替える。
  /// 核の確定で出た配送は実行せずに返す（呼び手が差し替えた後のポートで実行する。RR46-008）。
  fn reload<P: DaemonPorts>(&mut self, ports: &mut LoopPorts<'_, P>, clock: &dyn ClockPort) -> Handled {
    self.emit(clock, LogEvent::ReloadRequested);
    let owner = match ports {
      | LoopPorts::Production(owner) => Some(&**owner),
      | LoopPorts::None | LoopPorts::Observe(_) => None,
    };
    let (input, staged) = self.stage_reload(owner);
    let handled = self.handle(clock, RuntimeInput::Config(input));
    match handled.replies.first() {
      | Some(ControlReply::Reloaded(..)) => {
        if let (Some(fresh), LoopPorts::Production(owner)) = (staged, ports) {
          **owner = fresh;
        }
        self.emit(clock, LogEvent::ReloadApplied);
      },
      | Some(ControlReply::ReloadRejected(_)) => self.emit(clock, LogEvent::ReloadRejected),
      | _ => {},
    }
    self.log.set_level(self.core.view().config().daemon().log_level);
    handled
  }

  fn stage_reload<P: DaemonPorts>(&self, ports: Option<&P>) -> (ConfigInput, Option<P>) {
    let read = self.driver.read_config();
    let Some(owner) = ports else { return (read, None) };
    let candidate = match &read {
      | ConfigInput::ConfigRead { bytes, env } => ValidatedConfig::from_yaml(bytes, env).ok(),
      | ConfigInput::ConfigReadFailed { .. } | ConfigInput::ReloadRequested => None,
    };
    let Some(candidate) = candidate else { return (read, None) };
    match owner.rebuild(&candidate) {
      | Ok(staged) => (read, staged),
      | Err(violation) => (ConfigInput::ConfigReadFailed { violation }, None),
    }
  }

  /// 制御要求に答える。応答は核の確定の時点で組み、配送は実行せずに返す（呼び手が応答を送ってから実行する）。
  fn control<P: DaemonPorts>(
    &mut self,
    request: ControlRequest,
    clock: &dyn ClockPort,
    ports: &mut LoopPorts<'_, P>,
  ) -> (ControlResponse, Handled) {
    let ControlRequest { id, command } = request;
    let idle = Handled { replies: Vec::new(), requests: Vec::new(), flow: Flow::Continue };
    if !S::EMITS_REQUESTS && !command.is_read_only() {
      return (ControlResponse::error(Some(id), ControlErrorCode::DryRun), idle);
    }
    if let crate::ControlCommand::Status { repo } = &command {
      let answer = match status(&self.core.view(), repo.as_ref()) {
        | Ok(result) => ControlResponse::ok(id, result),
        | Err(code) => ControlResponse::error(Some(id), code),
      };
      return (answer, idle);
    }
    let handled = self.control_inputs(&command, ports, clock, idle);
    let answer = response(id, &command, &handled.replies, &self.core.view());
    if let Err(code) = &answer.outcome {
      let mut record = LogRecord::new(clock.now_millis(), LogEvent::ControlRejected).with_code(code.as_str());
      record.repo = command_repo(&command);
      self.log.emit(&record);
    }
    (answer, handled)
  }

  /// 要求の入力を順に核へ確定させ、受理されなかった時点で止める（後の入力は前の入力の受理を前提にする）。
  /// 出た要求は実行せずに貯める（各入力の確定で配送の行は `InFlight` になるので、後の入力が同じ行を出し直すことはない）。
  fn control_inputs<P: DaemonPorts>(
    &mut self,
    command: &crate::ControlCommand,
    ports: &mut LoopPorts<'_, P>,
    clock: &dyn ClockPort,
    mut last: Handled,
  ) -> Handled {
    let mut requests = Vec::new();
    for input in to_inputs(command) {
      last =
        if matches!(input, RuntimeInput::Config(_)) { self.reload(ports, clock) } else { self.handle(clock, input) };
      requests.append(&mut last.requests);
      let accepted = matches!(last.replies.first(), Some(ControlReply::Accepted));
      if matches!(last.flow, Flow::Stop(_)) || !accepted {
        break;
      }
    }
    last.requests = requests;
    last
  }

  /// 周期処理：標本 → タイマー → GitHub の観測（`polling.interval_sec` ごと。閉じ確認の取り直しも同じ間隔）→
  /// 保持期限の刈り込み（1 時間ごと）。起動直後の最初のティックだけは、PR の head を観測してから割当と配送を
  /// 行うよう、観測をタイマーより先に回す（REV46-009）。段の間ごとに停止の要求を確かめ、受けていれば残りの段を
  /// 飛ばす（どの段も単独で確定するので飛ばしても壊れない）。`--dry-run`（ポートなし）は周期処理をしない。
  fn tick<P: DaemonPorts>(&mut self, ports: &mut LoopPorts<'_, P>, clock: &dyn ClockPort) -> Flow {
    match ports {
      | LoopPorts::None => Flow::Continue,
      | LoopPorts::Production(owner) => self.tick_stage(&mut Stage::Production(&mut owner.bundle()), clock),
      | LoopPorts::Observe(adapters) => self.tick_stage(&mut Stage::Observe(&mut adapters.observation()), clock),
    }
  }

  fn tick_stage(&mut self, bundle: &mut Stage<'_, '_>, clock: &dyn ClockPort) -> Flow {
    let first = self.next_poll == TimestampSecs::new(0);
    let flow = self.sample(bundle, clock);
    if self.halted(&flow) {
      return flow;
    }
    if first {
      let flow = self.poll_due(bundle, clock);
      if self.halted(&flow) {
        return flow;
      }
    }
    for timer in TICK_TIMERS {
      let flow = self.drive_one(bundle, clock, RuntimeInput::Timer(timer));
      if self.halted(&flow) {
        return flow;
      }
    }
    if !first {
      let flow = self.poll_due(bundle, clock);
      if self.halted(&flow) {
        return flow;
      }
    }
    self.maintain(bundle, clock)
  }

  /// 残りの段を飛ばすか（止める流れか、停止の要求を受けた）。
  fn halted(&mut self, flow: &Flow) -> bool {
    matches!(flow, Flow::Stop(_)) || self.inbox.stop_requested()
  }

  fn poll_due(&mut self, ports: &mut Stage<'_, '_>, clock: &dyn ClockPort) -> Flow {
    let now = clock.now_secs();
    if now < self.next_poll {
      return Flow::Continue;
    }
    let polling = self.core.view().config().polling().clone();
    self.next_poll = now.saturating_add(polling.interval_sec);
    let flow = self.drive_one(ports, clock, RuntimeInput::Timer(TimerInput::IssueCloseSweep));
    if self.halted(&flow) || !polling.enabled {
      return flow;
    }
    self.poll(ports, clock)
  }

  fn maintain(&mut self, ports: &mut Stage<'_, '_>, clock: &dyn ClockPort) -> Flow {
    let now = clock.now_secs();
    if now < self.next_maintenance {
      return Flow::Continue;
    }
    self.next_maintenance = TimestampSecs::new(now.get().saturating_add(MAINTENANCE_EVERY_SECS));
    let flow = self.drive_one(ports, clock, RuntimeInput::Timer(TimerInput::Maintenance));
    self.emit(clock, LogEvent::MaintenanceDone);
    flow
  }

  /// ホスト資源と、今のリースの担当・引き継ぎ判定待ちの旧担当の標本を採る。`lsof` は 1 ティックに 1 回だけ
  /// （REV31-006）。`lsof` が失敗したら数えてログに出し、プロセスなしとして続ける（REV46-016）。heavy-queue の札は
  /// `lsof` と別に読めるので、`lsof` が失敗しても捨てない。
  fn sample(&mut self, ports: &mut Stage<'_, '_>, clock: &dyn ClockPort) -> Flow {
    let host = ports.observation().host.sample_budget();
    if let Err(error) = &host {
      let source = sample_source(error);
      bump(&mut self.tally.sample_failures, source);
      self.log.emit(&LogRecord::new(clock.now_millis(), LogEvent::HostSampleFailed).with_port(source));
    }
    let flow = self.drive_one(ports, clock, RuntimeInput::Heartbeat(HeartbeatInput::HostSampled(host)));
    if self.halted(&flow) {
      return flow;
    }
    let targets = self.sample_targets();
    let worktrees: Vec<_> = targets.iter().filter_map(|t| t.worktree.clone()).collect();
    let ActivityProbe { activities, process_scan_failure } = ports.observation().host.probe_activities(&worktrees);
    if let Some(error) = process_scan_failure {
      bump(&mut self.tally.sample_failures, "lsof");
      let record = LogRecord::new(clock.now_millis(), LogEvent::HostSampleFailed).with_port("lsof");
      self.log.emit(&record.with_code(kind_name(error.kind())));
    }
    for target in targets {
      if self.inbox.stop_requested() {
        return Flow::Continue;
      }
      let activity = target
        .worktree
        .as_ref()
        .and_then(|path| worktrees.iter().position(|w| w == path))
        .and_then(|i| activities.get(i).copied())
        .unwrap_or_default();
      let status = self.worker_status(ports, clock, &target);
      let input = HeartbeatInput::WorkerSampled {
        repo: target.repo,
        worker: target.worker,
        epoch: target.epoch,
        status,
        activity,
      };
      if let Flow::Stop(exit) = self.drive_one(ports, clock, RuntimeInput::Heartbeat(input)) {
        return Flow::Stop(exit);
      }
    }
    Flow::Continue
  }

  /// 担当の Orca の状態。取れなければ `Unknown` にし、失敗をログに出す。
  fn worker_status(
    &mut self,
    ports: &mut Stage<'_, '_>,
    clock: &dyn ClockPort,
    target: &SampleTarget,
  ) -> OrcaStatusSample {
    let started = Instant::now();
    ports.observation().orca.worker_status(&target.dispatch).unwrap_or_else(|error| {
      let failure = PortFailure {
        port: "orca",
        kind: error.kind(),
        task: Some(target.task.clone()),
        epoch: Some(target.epoch.get()),
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
      };
      self.log_failure(clock, &failure);
      OrcaStatusSample::Unknown
    })
  }

  /// 標本を採る担当（REV46-015）：タスクの今のリースと世代が一致する担当と、リースがなく `Queued` に戻った
  /// タスクの直近の担当（引き継ぎの判定で終了の標本を使う）。完了・エスカレーション・冷却中の古い担当は採らない。
  fn sample_targets(&self) -> Vec<SampleTarget> {
    let view = self.core.view();
    view
      .dispatches()
      .filter(|record| needs_sample(&view, record))
      .filter_map(|record| {
        Some(SampleTarget {
          repo: record.repo.clone(),
          worker: record.worker.clone(),
          epoch: record.epoch,
          task: record.task.clone(),
          dispatch: record.dispatch.clone()?,
          worktree: record.worktree.clone(),
        })
      })
      .collect()
  }

  fn poll(&mut self, ports: &mut Stage<'_, '_>, clock: &dyn ClockPort) -> Flow {
    let repos: Vec<RepoId> =
      self.core.view().config().repositories().iter().filter_map(|s| RepoId::parse(&s.repo).ok()).collect();
    for repo in repos {
      if self.inbox.stop_requested() {
        return Flow::Continue;
      }
      let started = Instant::now();
      let input = match ports.observation().github.fetch_repo_snapshot(&repo) {
        | Ok(snapshot) => {
          let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
          let mut record = LogRecord::new(clock.now_millis(), LogEvent::PollCompleted)
            .with_snapshot_counts(count(snapshot.issues.len()), count(snapshot.pull_requests.len()));
          record.repo = Some(repo.clone());
          record.duration_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
          self.log.emit(&record);
          ObservationInput::RepoSnapshotFetched(snapshot)
        },
        | Err(error) => {
          bump(&mut self.tally.poll_failures, (repo.as_str().to_string(), kind_name(error.kind())));
          let mut record = LogRecord::new(clock.now_millis(), LogEvent::PortFailed).with_port("gh");
          record.code = Some(kind_name(error.kind()));
          record.repo = Some(repo.clone());
          record.duration_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
          self.log.emit(&record);
          ObservationInput::FetchFailed { repo, task: None, error }
        },
      };
      if let Flow::Stop(exit) = self.drive_one(ports, clock, RuntimeInput::Observation(input)) {
        return Flow::Stop(exit);
      }
    }
    self.tally.rate_limit_remaining = ports.observation().github.rate_limit_remaining();
    Flow::Continue
  }
}

/// 標本を採る相手。
struct SampleTarget {
  repo: RepoId,
  worker: crate::WorkerId,
  epoch: worksteal_domain::FencingEpoch,
  task: crate::TaskUlid,
  dispatch: crate::DispatchId,
  worktree: Option<crate::WorktreePath>,
}

fn needs_sample(view: &RuntimeView<'_>, record: &DispatchRecord) -> bool {
  let key = record.task.to_key();
  let Some(task) = view.scheduler().pools.iter().flat_map(|pool| pool.tasks.iter()).find(|task| task.key == key) else {
    return false;
  };
  match task.active_lease {
    | Some(lease) => lease.epoch == record.epoch,
    | None => task.state == TaskState::Queued,
  }
}

fn command_repo(command: &crate::ControlCommand) -> Option<RepoId> {
  use crate::ControlCommand as C;
  match command {
    | C::Enqueue { repo, .. }
    | C::Exclude { repo, .. }
    | C::Unexclude { repo, .. }
    | C::Reprioritize { repo, .. }
    | C::CompleteTask { repo, .. }
    | C::RecoverTask { repo, .. }
    | C::VerifyEpoch { repo, .. }
    | C::ReportComplete { repo, .. }
    | C::ReportStatus { repo, .. } => Some(repo.clone()),
    | C::Pause { repo } | C::Resume { repo } | C::Status { repo } => repo.clone(),
    | C::Reload => None,
  }
}

/// 失敗の種類の名前（`worksteal_github_poll_failures_total` の `kind`、ログの `code`）。
const fn kind_name(kind: PortErrorKind) -> &'static str {
  match kind {
    | PortErrorKind::Unavailable => "unavailable",
    | PortErrorKind::StartUnconfirmed => "start_unconfirmed",
    | PortErrorKind::LookupHeld(cause) => cause.code(),
    | PortErrorKind::StopUnknown => "stop_unknown",
    | PortErrorKind::RateLimited => "rate_limited",
    | PortErrorKind::Malformed => "malformed",
    | PortErrorKind::Rejected => "rejected",
  }
}

/// `sample_budget` の失敗の観測元。`heavy-queue` の失敗は文面の接頭辞で分かる（それ以外は `sysctl`）。
fn sample_source(error: &PortError) -> &'static str {
  if error.detail().starts_with("heavy-queue") { "heavy_queue" } else { "sysctl" }
}

impl<S: CommitSink, W> core::fmt::Debug for DaemonRunner<S, W> {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("DaemonRunner").field("planning", &!S::EMITS_REQUESTS).finish_non_exhaustive()
  }
}
