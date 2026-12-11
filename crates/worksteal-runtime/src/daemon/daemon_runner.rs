//! 単一イベントループ：受信口・シグナル・タイマーの入力を順に核へ通し、ポート要求を同じスレッドで実行する。

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use worksteal_domain::TimestampSecs;

use super::control_route::{response, status, to_inputs};
use super::{DaemonExit, LoopMessage};
use crate::{
  ClockPort, CommitSink, ConfigInput, ControlErrorCode, ControlInput, ControlReply, ControlRequest, ControlResponse,
  HeartbeatInput, LogEvent, LogRecord, LogSink, MetricsSnapshot, ObservationInput, OrcaStatusSample, PortBundle,
  PortError, PortErrorKind, RepoId, RuntimeCore, RuntimeEnvelope, RuntimeInput, SyncDriver, TimerInput,
  WorktreeActivity, render_prometheus,
};

/// 保持期限の刈り込みの間隔。
const MAINTENANCE_EVERY_SECS: u64 = 3_600;
/// タイマーで流す周期処理（順序どおり）。
const TICK_TIMERS: [TimerInput; 4] =
  [TimerInput::CooldownSweep, TimerInput::StalePrSweep, TimerInput::OutboxDue, TimerInput::ScheduleRound];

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

/// ループの続け方。
enum Flow {
  Continue,
  Stop(DaemonExit),
}

/// 単一イベントループ。`ports` が `None`（`--dry-run`）なら、核はポート要求を出さず、標本採りとポーリングもしない。
pub struct DaemonRunner<S: CommitSink> {
  core: RuntimeCore<S>,
  driver: SyncDriver,
  inbox: Receiver<LoopMessage>,
  log: LogSink,
  dry_run: bool,
  tally: ShellTally,
  next_poll: TimestampSecs,
  next_maintenance: TimestampSecs,
}

impl<S: CommitSink> DaemonRunner<S> {
  /// ループを組む。`dry_run` なら状態を変える制御要求に `DryRun` を返す。
  pub fn new(
    core: RuntimeCore<S>,
    driver: SyncDriver,
    inbox: Receiver<LoopMessage>,
    log: LogSink,
    dry_run: bool,
  ) -> Self {
    Self {
      core,
      driver,
      inbox,
      log,
      dry_run,
      tally: ShellTally::default(),
      next_poll: TimestampSecs::new(0),
      next_maintenance: TimestampSecs::new(0),
    }
  }

  /// 核（試験の検査用）。
  pub const fn core(&self) -> &RuntimeCore<S> {
    &self.core
  }

  /// `Restarted` を流してから、停止の要求か核の失敗までループする。周期処理は `daemon.tick_interval_sec` ごと。
  pub fn run(&mut self, ports: &mut Option<PortBundle<'_>>, clock: &dyn ClockPort) -> DaemonExit {
    if let Flow::Stop(exit) = self.input(ports, clock, RuntimeInput::Restarted).1 {
      return exit;
    }
    self.emit(clock, LogEvent::DaemonReady);
    let mut next_tick = Instant::now();
    loop {
      let wait = next_tick.saturating_duration_since(Instant::now());
      let flow = match self.inbox.recv_timeout(wait) {
        | Ok(message) => self.on_message(message, ports, clock),
        | Err(RecvTimeoutError::Timeout) => {
          next_tick = Instant::now().checked_add(self.tick_interval()).unwrap_or_else(Instant::now);
          self.tick(ports, clock)
        },
        | Err(RecvTimeoutError::Disconnected) => Flow::Stop(DaemonExit::Stopped),
      };
      if let Flow::Stop(exit) = flow {
        return exit;
      }
    }
  }

  fn tick_interval(&self) -> Duration {
    Duration::from_secs(self.core.view().config().daemon().tick_interval_sec.get().max(1))
  }

  fn emit(&mut self, clock: &dyn ClockPort, event: LogEvent) {
    self.log.emit(&LogRecord::new(clock.now_millis(), event));
  }

  /// 1 入力を要求がなくなるまで処理する。確定の失敗はログに残して止める。
  fn input(
    &mut self,
    ports: &mut Option<PortBundle<'_>>,
    clock: &dyn ClockPort,
    input: RuntimeInput,
  ) -> (Vec<ControlReply>, Flow) {
    let now = clock.now_secs();
    let (replies, fatal) = match ports.as_mut() {
      | Some(ports) => {
        let report = self.driver.drive(&mut self.core, ports, RuntimeEnvelope { now, input });
        (report.replies, report.fatal)
      },
      | None => {
        let outputs = self.core.handle(RuntimeEnvelope { now, input });
        (outputs.replies, outputs.fatal)
      },
    };
    if fatal.is_some() {
      self.emit(clock, LogEvent::FatalStop);
      return (replies, Flow::Stop(DaemonExit::Fatal));
    }
    (replies, Flow::Continue)
  }

  fn on_message(&mut self, message: LoopMessage, ports: &mut Option<PortBundle<'_>>, clock: &dyn ClockPort) -> Flow {
    match message {
      | LoopMessage::Control { request, reply } => {
        let (answer, flow) = self.control(request, ports, clock);
        let _ = reply.try_send(answer);
        flow
      },
      | LoopMessage::Metrics { reply } => {
        let (replies, flow) = self.input(ports, clock, RuntimeInput::Control(ControlInput::RenderMetrics));
        if let Some(ControlReply::Metrics(snapshot)) = replies.into_iter().next() {
          let mut snapshot = *snapshot;
          self.tally.merge_into(&mut snapshot);
          let _ = reply.try_send(render_prometheus(&snapshot));
        }
        flow
      },
      | LoopMessage::Webhook(delivery) => {
        self.input(ports, clock, RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery))).1
      },
      | LoopMessage::WebhookResult(result) => {
        bump(&mut self.tally.webhook_results, result);
        Flow::Continue
      },
      | LoopMessage::Reload => self.reload(ports, clock).1,
      | LoopMessage::Shutdown => {
        self.emit(clock, LogEvent::ShutdownRequested);
        Flow::Stop(DaemonExit::Stopped)
      },
    }
  }

  fn reload(&mut self, ports: &mut Option<PortBundle<'_>>, clock: &dyn ClockPort) -> (Vec<ControlReply>, Flow) {
    self.emit(clock, LogEvent::ReloadRequested);
    let (replies, flow) = self.input(ports, clock, RuntimeInput::Config(ConfigInput::ReloadRequested));
    match replies.first() {
      | Some(ControlReply::Reloaded(_)) => self.emit(clock, LogEvent::ReloadApplied),
      | Some(ControlReply::ReloadRejected(_)) => self.emit(clock, LogEvent::ReloadRejected),
      | _ => {},
    }
    self.log.set_level(self.core.view().config().daemon().log_level);
    (replies, flow)
  }

  fn control(
    &mut self,
    request: ControlRequest,
    ports: &mut Option<PortBundle<'_>>,
    clock: &dyn ClockPort,
  ) -> (ControlResponse, Flow) {
    let ControlRequest { id, command } = request;
    if self.dry_run && !command.is_read_only() {
      return (ControlResponse::error(Some(id), ControlErrorCode::DryRun), Flow::Continue);
    }
    if let crate::ControlCommand::Status { repo } = &command {
      let answer = match status(&self.core.view(), repo.as_ref()) {
        | Ok(result) => ControlResponse::ok(id, result),
        | Err(code) => ControlResponse::error(Some(id), code),
      };
      return (answer, Flow::Continue);
    }
    let (replies, flow) = self.control_inputs(&command, ports, clock);
    let answer = response(id, &command, &replies, &self.core.view());
    if let Err(code) = &answer.outcome {
      let mut record = LogRecord::new(clock.now_millis(), LogEvent::ControlRejected).with_code(code.as_str());
      record.repo = command_repo(&command);
      self.log.emit(&record);
    }
    (answer, flow)
  }

  /// 要求の入力を順に通し、受理されなかった時点で止める（後の入力は前の入力の受理を前提にする）。
  fn control_inputs(
    &mut self,
    command: &crate::ControlCommand,
    ports: &mut Option<PortBundle<'_>>,
    clock: &dyn ClockPort,
  ) -> (Vec<ControlReply>, Flow) {
    let mut last = (Vec::new(), Flow::Continue);
    for input in to_inputs(command) {
      last = if matches!(input, RuntimeInput::Config(_)) {
        self.reload(ports, clock)
      } else {
        self.input(ports, clock, input)
      };
      let accepted = matches!(last.0.first(), Some(ControlReply::Accepted));
      if matches!(last.1, Flow::Stop(_)) || !accepted {
        break;
      }
    }
    last
  }

  /// 周期処理：標本 → タイマー → GitHub の観測（`polling.interval_sec` ごと。閉じ確認の取り直しも同じ間隔）→
  /// 保持期限の刈り込み（1 時間ごと）。`--dry-run`（ポートなし）は周期処理をしない（計画の模擬で状態を進めない）。
  fn tick(&mut self, ports: &mut Option<PortBundle<'_>>, clock: &dyn ClockPort) -> Flow {
    let Some(bundle) = ports.as_mut() else { return Flow::Continue };
    if let Flow::Stop(exit) = self.sample(bundle, clock) {
      return Flow::Stop(exit);
    }
    for timer in TICK_TIMERS {
      if let Flow::Stop(exit) = self.drive_one(bundle, clock, RuntimeInput::Timer(timer)) {
        return Flow::Stop(exit);
      }
    }
    let now = clock.now_secs();
    if now >= self.next_poll {
      let polling = self.core.view().config().polling().clone();
      self.next_poll = now.saturating_add(polling.interval_sec);
      if let Flow::Stop(exit) = self.drive_one(bundle, clock, RuntimeInput::Timer(TimerInput::IssueCloseSweep)) {
        return Flow::Stop(exit);
      }
      if polling.enabled
        && let Flow::Stop(exit) = self.poll(bundle, clock)
      {
        return Flow::Stop(exit);
      }
    }
    if now >= self.next_maintenance {
      self.next_maintenance = TimestampSecs::new(now.get().saturating_add(MAINTENANCE_EVERY_SECS));
      let flow = self.drive_one(bundle, clock, RuntimeInput::Timer(TimerInput::Maintenance));
      self.emit(clock, LogEvent::MaintenanceDone);
      return flow;
    }
    Flow::Continue
  }

  fn drive_one(&mut self, ports: &mut PortBundle<'_>, clock: &dyn ClockPort, input: RuntimeInput) -> Flow {
    let report = self.driver.drive(&mut self.core, ports, RuntimeEnvelope { now: clock.now_secs(), input });
    if report.fatal.is_some() {
      self.emit(clock, LogEvent::FatalStop);
      return Flow::Stop(DaemonExit::Fatal);
    }
    Flow::Continue
  }

  /// ホスト資源と、終わっていないタスクの担当の標本を採る。`lsof` は 1 ティックに 1 回だけ（REV31-006）。
  fn sample(&mut self, ports: &mut PortBundle<'_>, clock: &dyn ClockPort) -> Flow {
    let host = ports.host.sample_budget();
    if let Err(error) = &host {
      bump(&mut self.tally.sample_failures, sample_source(error));
      self.log.emit(&LogRecord::new(clock.now_millis(), LogEvent::HostSampleFailed).with_port("host"));
    }
    if let Flow::Stop(exit) = self.drive_one(ports, clock, RuntimeInput::Heartbeat(HeartbeatInput::HostSampled(host))) {
      return Flow::Stop(exit);
    }
    let targets = self.sample_targets();
    let worktrees: Vec<_> = targets.iter().filter_map(|t| t.worktree.clone()).collect();
    let activities = ports.host.probe_activities(&worktrees).unwrap_or_else(|_| {
      bump(&mut self.tally.sample_failures, "lsof");
      vec![WorktreeActivity::default(); worktrees.len()]
    });
    let activity_of = |path: &crate::WorktreePath| {
      worktrees.iter().position(|w| w == path).and_then(|i| activities.get(i).copied()).unwrap_or_default()
    };
    for target in targets {
      let status = ports.orca.worker_status(&target.dispatch).unwrap_or(OrcaStatusSample::Unknown);
      let activity = target.worktree.as_ref().map(activity_of).unwrap_or_default();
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

  /// dispatch ID の分かっている担当のうち、タスクが完了していないもの。
  fn sample_targets(&self) -> Vec<SampleTarget> {
    let view = self.core.view();
    view
      .dispatches()
      .filter(|record| {
        let key = record.task.to_key();
        view
          .scheduler()
          .pools
          .iter()
          .flat_map(|pool| pool.tasks.iter())
          .any(|task| task.key == key && task.state != worksteal_domain::TaskState::Completed)
      })
      .filter_map(|record| {
        Some(SampleTarget {
          repo: record.repo.clone(),
          worker: record.worker.clone(),
          epoch: record.epoch,
          dispatch: record.dispatch.clone()?,
          worktree: record.worktree.clone(),
        })
      })
      .collect()
  }

  fn poll(&mut self, ports: &mut PortBundle<'_>, clock: &dyn ClockPort) -> Flow {
    let repos: Vec<RepoId> =
      self.core.view().config().repositories().iter().filter_map(|s| RepoId::parse(&s.repo).ok()).collect();
    for repo in repos {
      let input = match ports.github.fetch_repo_snapshot(&repo) {
        | Ok(snapshot) => ObservationInput::RepoSnapshotFetched(snapshot),
        | Err(error) => {
          bump(&mut self.tally.poll_failures, (repo.as_str().to_string(), poll_failure_kind(&error)));
          let mut record = LogRecord::new(clock.now_millis(), LogEvent::PortFailed).with_port("gh");
          record.code = Some(poll_failure_kind(&error));
          record.repo = Some(repo.clone());
          self.log.emit(&record);
          ObservationInput::FetchFailed { repo, task: None, error }
        },
      };
      if let Flow::Stop(exit) = self.drive_one(ports, clock, RuntimeInput::Observation(input)) {
        return Flow::Stop(exit);
      }
    }
    self.tally.rate_limit_remaining = ports.github.rate_limit_remaining();
    Flow::Continue
  }
}

/// 標本を採る相手。
struct SampleTarget {
  repo: RepoId,
  worker: crate::WorkerId,
  epoch: worksteal_domain::FencingEpoch,
  dispatch: crate::DispatchId,
  worktree: Option<crate::WorktreePath>,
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

/// `worksteal_github_poll_failures_total` の `kind`。
const fn poll_failure_kind(error: &PortError) -> &'static str {
  match error.kind() {
    | PortErrorKind::Unavailable => "unavailable",
    | PortErrorKind::RateLimited => "rate_limited",
    | PortErrorKind::Malformed => "malformed",
    | PortErrorKind::Rejected => "rejected",
  }
}

/// `sample_budget` の失敗の観測元。`heavy-queue` の失敗は文面の接頭辞で分かる（それ以外は `sysctl`）。
fn sample_source(error: &PortError) -> &'static str {
  if error.detail().starts_with("heavy-queue") { "heavy_queue" } else { "sysctl" }
}

impl<S: CommitSink> core::fmt::Debug for DaemonRunner<S> {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("DaemonRunner").field("dry_run", &self.dry_run).finish_non_exhaustive()
  }
}
