//! sans-I/O の核。入力 1 つを処理し、確定を `CommitSink` に書き、外部呼び出しを要求として返す。
//!
//! 核はポートを持たない。時刻は入力の値、外部判定（起動前ゲート・作業ツリー検査）は「要求を出し、結果を入力で
//! 受け取り、1 回の割当でだけ消費する」2 相で扱う。ドメインの遷移はすべて `CoreGateway` を通す。

mod assignment;
mod commit_flow;
mod commit_sink;
mod config_input;
mod config_lookup;
mod control_input;
mod control_reply;
mod control_step;
mod delivery_input;
mod dry_run_sink;
mod env_snapshot;
mod fatal_error;
mod gate_input;
mod heartbeat_input;
mod heartbeat_step;
mod interrupt_state;
mod maintenance_step;
mod metric_tally;
mod metrics_step;
mod observation_input;
mod observation_mapping;
mod observation_step;
mod outbox_rendering;
mod outbox_step;
mod pending_assignments;
mod planned_operation;
mod pool_control;
mod pool_reconciliation;
mod port_request;
mod refetch_evidence;
mod refetch_groups;
mod refetch_step;
mod reload_step;
mod report_control;
mod report_step;
mod runtime_counters;
mod runtime_envelope;
mod runtime_input;
mod runtime_outputs;
mod runtime_view;
mod schedule_round;
mod step_entropy;
mod sweep_step;
mod task_control;
mod timer_input;

use std::collections::BTreeMap;

pub use commit_sink::CommitSink;
pub use config_input::ConfigInput;
pub use control_input::ControlInput;
pub use control_reply::ControlReply;
pub use delivery_input::DeliveryInput;
pub use dry_run_sink::{DryRunSink, build_dry_run};
pub use env_snapshot::EnvSnapshot;
pub use fatal_error::FatalError;
pub use gate_input::GateInput;
pub use heartbeat_input::HeartbeatInput;
pub use interrupt_state::InterruptState;
use metric_tally::MetricTally;
pub use observation_input::ObservationInput;
use pending_assignments::PendingAssignments;
pub use planned_operation::PlannedOperation;
pub use pool_control::PoolControl;
pub use port_request::PortRequest;
pub use report_control::ReportControl;
pub use runtime_counters::RuntimeCounters;
pub use runtime_envelope::RuntimeEnvelope;
pub use runtime_input::RuntimeInput;
pub use runtime_outputs::RuntimeOutputs;
pub use runtime_view::RuntimeView;
use step_entropy::StepEntropy;
pub use task_control::TaskControl;
pub use timer_input::TimerInput;
use worksteal_domain::{FencingEpoch, PrNumber, TaskKey, TimestampSecs};

use crate::{
  ActiveConfig, CoreGateway, DispatchRecord, MonotonicUlidGenerator, OrcaStatusSample, OutboxLedger, RepoId,
  ShellRecords, TaskUlid, ValidatedConfig, WorkerId,
};

/// 単一ライターの核。`S` が確定の書き込み先を決める（本番は `SqliteStore`、dry-run は `DryRunSink`）。
#[derive(Debug)]
pub struct RuntimeCore<S: CommitSink> {
  gateway: CoreGateway,
  sink: S,
  config: ActiveConfig,
  outbox: OutboxLedger,
  pending: PendingAssignments,
  preparing_launch: Option<(crate::IdempotencyKey, crate::ConfigHash)>,
  counters: RuntimeCounters,
  dispatches: BTreeMap<(RepoId, TaskUlid), DispatchRecord>,
  samples: BTreeMap<(RepoId, WorkerId, FencingEpoch), OrcaStatusSample>,
  malformed_fetches: BTreeMap<(RepoId, TaskUlid), u32>,
  issue_observations: BTreeMap<(RepoId, worksteal_domain::IssueNumber), crate::IssueObservation>,
  refetch: BTreeMap<crate::WebhookKey, crate::RefetchOrder>,
  fetch_deadlines: BTreeMap<crate::WebhookKey, TimestampSecs>,
  issued_fetches: BTreeMap<crate::WebhookKey, BTreeMap<u64, u64>>,
  observation_revision: u64,
  issue_revisions: BTreeMap<(RepoId, worksteal_domain::IssueNumber), u64>,
  webhooks: BTreeMap<crate::WebhookKey, TimestampSecs>,
  tally: MetricTally,
  pr_heads: BTreeMap<(RepoId, PrNumber), String>,
  reload_failures: u64,
  applied_hash: String,
  ulids: MonotonicUlidGenerator<StepEntropy>,
  clock: TimestampSecs,
  /// 停止を受けた後の最終確定（RRR46-002）。立っていれば期限の来た行を `InFlight` にしない（実行されない配送で
  /// 試行の上限を空費しない。行はそのまま残り、再起動の復旧で配送する）。
  dispatch_held: bool,
}

impl<S: CommitSink> RuntimeCore<S> {
  /// 復元したゲートウェイと Shell 側の行から核を組む。プールの整合と配送中の行の復旧は `Restarted` で行う。
  pub fn new(gateway: CoreGateway, sink: S, config: ValidatedConfig, shell: ShellRecords) -> Self {
    let last_key = gateway.scheduler().pools.iter().flat_map(|pool| pool.tasks.iter().map(|task| task.key)).max();
    let ulids = match last_key {
      | Some(key) => MonotonicUlidGenerator::resume_after(StepEntropy::default(), key),
      | None => MonotonicUlidGenerator::new(StepEntropy::default()),
    };
    let dispatches = shell.dispatches.into_iter().map(|d| ((d.repo.clone(), d.task.clone()), d)).collect();
    Self {
      gateway,
      sink,
      config: ActiveConfig::new(config),
      outbox: OutboxLedger::from_open_rows(shell.outbox),
      pending: PendingAssignments::default(),
      preparing_launch: None,
      counters: RuntimeCounters::default(),
      dispatches,
      samples: BTreeMap::new(),
      malformed_fetches: BTreeMap::new(),
      issue_observations: shell
        .issue_observations
        .into_iter()
        .map(|fact| ((fact.repo.clone(), fact.number), fact))
        .collect(),
      refetch: shell.refetch.into_iter().map(|o| (o.delivery.clone(), o)).collect(),
      fetch_deadlines: BTreeMap::new(),
      issued_fetches: BTreeMap::new(),
      observation_revision: 0,
      issue_revisions: BTreeMap::new(),
      webhooks: shell.webhook_deliveries.into_iter().collect(),
      tally: MetricTally::default(),
      pr_heads: BTreeMap::new(),
      reload_failures: shell.reload_failures,
      applied_hash: shell.config_hash,
      ulids,
      clock: TimestampSecs::new(0),
      dispatch_held: false,
    }
  }

  /// 1 入力を処理する。失敗は応答に載せ、確定の失敗だけを `fatal` で返す（ドライバは核を捨てる）。
  pub fn handle(&mut self, envelope: RuntimeEnvelope) -> RuntimeOutputs {
    let mut out = RuntimeOutputs::default();
    let now = envelope.now.max(self.clock);
    self.clock = now;
    match envelope.input {
      | RuntimeInput::Timer(input) => self.on_timer(input, now, &mut out),
      | RuntimeInput::Observation(input) => self.on_observation(input, now, &mut out),
      | RuntimeInput::Heartbeat(input) => self.on_heartbeat(input, now, &mut out),
      | RuntimeInput::Gate(input) => self.on_gate(input, now, &mut out),
      | RuntimeInput::Delivery(input) => self.on_delivery(input, now, &mut out),
      | RuntimeInput::Control(input) => self.on_control(input, now, &mut out),
      | RuntimeInput::Config(input) => self.on_config(input, now, &mut out),
      | RuntimeInput::Restarted => self.on_restarted(now, &mut out),
    }
    if out.fatal.is_none() && !self.dispatch_held {
      self.dispatch_due(now, &mut out);
    }
    out
  }

  /// 停止の要求を受けた後に呼ぶ。以後の入力は確定するが、期限の来た行の配送は始めない（RRR46-002）。
  pub fn hold_dispatch(&mut self) {
    self.dispatch_held = true;
  }

  /// 読み取り専用ビュー。
  pub fn view(&self) -> RuntimeView<'_> {
    RuntimeView {
      gateway: &self.gateway,
      outbox: self.outbox.rows(),
      counters: self.counters,
      config: self.config.current(),
      dispatches: &self.dispatches,
    }
  }

  /// 書き込み口（dry-run の計画を読む）。
  pub const fn sink(&self) -> &S {
    &self.sink
  }
  /// 計画の核が積んだ計画を取り出す（本番の核は常に空）。
  pub fn drain_planned(&mut self) -> Vec<PlannedOperation> {
    self.sink.drain_planned()
  }

  fn on_timer(&mut self, input: TimerInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | TimerInput::CooldownSweep => self.sweep_cooldown(now, out),
      | TimerInput::StalePrSweep => self.sweep_stale_prs(now, out),
      | TimerInput::IssueCloseSweep => self.sweep_issue_closures(out),
      | TimerInput::ScheduleRound => self.schedule_round(now, out),
      | TimerInput::OutboxDue => self.retry_fetches(now, out),
      | TimerInput::Maintenance => self.maintain(now, out),
    }
  }

  /// ポート要求を出す。要求はすべてここを通す。`EMITS_REQUESTS` が偽の核（dry-run）は出さない。
  fn request(out: &mut RuntimeOutputs, request: PortRequest) {
    if S::EMITS_REQUESTS {
      out.requests.push(request);
    }
  }

  /// 新しいタスクのキー（決定的な乱数部の単調 ULID）。
  fn fresh_task_key(&mut self, now: TimestampSecs) -> Result<TaskKey, crate::UlidError> {
    self.ulids.next(now.get().saturating_mul(1000))
  }
}
