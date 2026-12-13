//! 同期ドライバ：核の要求をポートの借用の束で順に実行し、結果を入力として核へ戻す。
//!
//! 試験・MBT・クラッシュ再起動の PBT が共通に使う。3e の常駐デーモンはスレッドで同じことをする。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Instant;

mod drive_report;
mod port_failure;

pub use drive_report::DriveReport;
pub use port_failure::PortFailure;

use crate::{
  ClockPort, CommitSink, ConfigInput, DeliveryInput, DeliveryOutcome, EnvSnapshot, FatalError, GateInput,
  InterruptOrder, LaunchOrder, LieutenantMessage, ObservationInput, OutboxPayload, PortBundle, PortError, PortRequest,
  RuntimeCore, RuntimeEnvelope, RuntimeInput, WorkerLaunch, WorktreeAssignment, WorktreePath, read_config_bounded,
};

#[derive(Clone, Copy)]
pub(crate) enum DriveCheck {
  Stop,
  AuthorizationPending,
}

/// 設定ファイルの場所を知っている同期ドライバ。
#[derive(Debug, Clone)]
pub struct SyncDriver {
  config_path: PathBuf,
  env: EnvSnapshot,
  step_limit: usize,
}

impl SyncDriver {
  /// 1 回の `drive` で処理する入力の上限（要求と結果の往復が終わらない場合の歯止め）。
  pub const MAX_STEPS: usize = 10_000;

  /// 再読込で読む設定ファイルと、そのときに渡す環境変数名の集合。
  pub const fn new(config_path: PathBuf, env: EnvSnapshot) -> Self {
    Self { config_path, env, step_limit: Self::MAX_STEPS }
  }

  /// 1 回の `drive` で処理する入力の上限を変える（既定は `MAX_STEPS`）。
  #[must_use]
  pub const fn with_step_limit(mut self, step_limit: usize) -> Self {
    self.step_limit = step_limit;
    self
  }

  /// 再読込で読む設定ファイルを有界読込し、核へ渡す入力にする（読めなければ `ConfigReadFailed`）。
  pub fn read_config(&self) -> ConfigInput {
    match read_config_bounded(&self.config_path) {
      | Ok(bytes) => ConfigInput::ConfigRead { bytes, env: self.env.clone() },
      | Err(violation) => ConfigInput::ConfigReadFailed { violation },
    }
  }

  /// 入力を 1 つ処理し、出た要求を実行して結果を核へ戻すことを、要求がなくなるまで繰り返す（各結果には外部処理完了後の時刻を使う）。
  /// 上限に達した時点で処理していない入力（実行済みの要求の結果を含む）が残っていれば、捨てずに
  /// `FatalError::StepLimitExceeded` を返す（配送中の行は再起動の復旧で出し直す）。
  pub fn drive<S: CommitSink>(
    &self,
    core: &mut RuntimeCore<S>,
    ports: &mut PortBundle<'_>,
    clock: &dyn ClockPort,
    input: RuntimeInput,
  ) -> DriveReport {
    self.drive_until(core, ports, clock, input, &mut || false)
  }

  /// `drive` と同じ。ただし要求を 1 つ実行する前ごと（起動命令は段の間ごと）に `stop` を問う。真になった後は
  /// 新しい要求を実行しない（`interrupted`）。最終認可後、送信要求を実行する前に止まった場合は未送信を確定する。
  /// 初段の未実行配送は再起動で復旧する。実行済みの要求の結果は最後まで核へ通して確定する（RR46-002）。
  pub fn drive_until<S: CommitSink>(
    &self,
    core: &mut RuntimeCore<S>,
    ports: &mut PortBundle<'_>,
    clock: &dyn ClockPort,
    input: RuntimeInput,
    stop: &mut dyn FnMut() -> bool,
  ) -> DriveReport {
    let mut report = DriveReport { steps: 1, ..DriveReport::default() };
    let outputs = core.handle(RuntimeEnvelope { now: clock.now_secs(), input });
    report.replies = outputs.replies;
    if outputs.fatal.is_some() {
      report.fatal = outputs.fatal;
      return report;
    }
    self.run_requests(
      core,
      ports,
      clock,
      outputs.requests,
      &mut |check| matches!(check, DriveCheck::Stop) && stop(),
      report,
    )
  }

  /// 核がすでに出した要求（`RuntimeCore::handle` の `requests`）から駆動を続ける。制御要求の応答を先に返して
  /// から配送を行うときに使う（RR46-001）。停止の扱いは `drive_until` と同じ。
  pub fn resume_until<S: CommitSink>(
    &self,
    core: &mut RuntimeCore<S>,
    ports: &mut PortBundle<'_>,
    clock: &dyn ClockPort,
    requests: Vec<PortRequest>,
    stop: &mut dyn FnMut() -> bool,
  ) -> DriveReport {
    self.run_requests(
      core,
      ports,
      clock,
      requests,
      &mut |check| matches!(check, DriveCheck::Stop) && stop(),
      DriveReport::default(),
    )
  }

  pub(crate) fn run_requests<S: CommitSink>(
    &self,
    core: &mut RuntimeCore<S>,
    ports: &mut PortBundle<'_>,
    clock: &dyn ClockPort,
    requests: Vec<PortRequest>,
    check: &mut dyn FnMut(DriveCheck) -> bool,
    mut report: DriveReport,
  ) -> DriveReport {
    let mut pending = VecDeque::from(requests);
    while let Some(request) = pending.pop_front() {
      if check(DriveCheck::Stop) {
        report.interrupted = true;
        rollback_unstarted_requests(core, clock, &mut report, std::iter::once(request).chain(pending));
        break;
      }
      if report.steps >= self.step_limit {
        report.fatal = Some(FatalError::StepLimitExceeded { pending: pending.len().saturating_add(1) });
        break;
      }
      let (input, failure) = self.execute_traced(ports, request, &mut || check(DriveCheck::Stop));
      report.failures.extend(failure);
      let Some(mut input) = input else {
        report.interrupted = true;
        rollback_unstarted_requests(core, clock, &mut report, pending);
        break;
      };
      report.steps += 1;
      if check(DriveCheck::Stop) {
        core.hold_dispatch();
        report.interrupted = true;
      }
      if let RuntimeInput::Delivery(DeliveryInput { outcome: DeliveryOutcome::Prepared { permitted, .. }, .. }) =
        &mut input
        && check(DriveCheck::AuthorizationPending)
      {
        *permitted = false;
      }
      // 次の外部操作を始める前に、この操作の結果を永続化する。
      let outputs = core.handle(RuntimeEnvelope { now: clock.now_secs(), input });
      report.replies.extend(outputs.replies);
      report.fatal = outputs.fatal;
      if report.fatal.is_some() {
        break;
      }
      if report.interrupted {
        rollback_unstarted_requests(core, clock, &mut report, outputs.requests.into_iter().chain(pending));
        break;
      }
      for next in outputs.requests {
        if matches!(next, PortRequest::StartPrepared { .. }) {
          pending.push_front(next);
        } else {
          pending.push_back(next);
        }
      }
    }
    report
  }

  /// 要求を 1 つ実行し、核へ戻す入力を返す。
  pub fn execute(&self, ports: &mut PortBundle<'_>, request: PortRequest) -> RuntimeInput {
    match request {
      | PortRequest::Deliver { key, payload } => {
        RuntimeInput::Delivery(DeliveryInput { key, outcome: deliver(ports, &payload) })
      },
      | other => self.execute_other(ports, other),
    }
  }

  /// `execute` に、配送の失敗の記録（操作口・種類・タスク・世代・所要時間）を添える。起動命令の段の間で
  /// Git 準備中の停止は既存の InFlight 回復に任せ、Orca の照合中断は核へ返して試行予約を戻す。
  fn execute_traced(
    &self,
    ports: &mut PortBundle<'_>,
    request: PortRequest,
    stop: &mut dyn FnMut() -> bool,
  ) -> (Option<RuntimeInput>, Option<PortFailure>) {
    let started = Instant::now();
    let (key, payload) = match request {
      | PortRequest::StartPrepared { order, worktree } => {
        let outcome = send_prepared(ports, &order, worktree, stop);
        let target = (Some(order.launch.task.clone()), Some(order.launch.epoch.get()));
        let failure = delivery_failure(&outcome, "orca", target, started);
        return (Some(RuntimeInput::Delivery(DeliveryInput { key: order.launch.idempotency_key, outcome })), failure);
      },
      | PortRequest::Deliver { key, payload } => (key, payload),
      | PortRequest::ReconcileStart { key, repo, orca_repo_id, worktree, record_start } => {
        let outcome = lookup_start(ports, &key, &repo, &orca_repo_id, worktree, record_start, stop);
        return (Some(RuntimeInput::Delivery(DeliveryInput { key, outcome })), None);
      },
      | other => return (Some(self.execute_other(ports, other)), None),
    };
    let Some((outcome, port)) = deliver_from(ports, &payload, stop) else { return (None, None) };
    let failure = delivery_failure(&outcome, port, payload_target(&payload), started);
    (Some(RuntimeInput::Delivery(DeliveryInput { key, outcome })), failure)
  }

  fn execute_other(&self, ports: &mut PortBundle<'_>, request: PortRequest) -> RuntimeInput {
    match request {
      | PortRequest::StartPrepared { order, worktree } => {
        let outcome = send_prepared(ports, &order, worktree, &mut || false);
        RuntimeInput::Delivery(DeliveryInput { key: order.launch.idempotency_key, outcome })
      },
      | PortRequest::Deliver { key, payload } => {
        RuntimeInput::Delivery(DeliveryInput { key, outcome: deliver(ports, &payload) })
      },
      | PortRequest::ReconcileStart { key, repo, orca_repo_id, worktree, record_start } => {
        let outcome = lookup_start(ports, &key, &repo, &orca_repo_id, worktree, record_start, &mut || false);
        RuntimeInput::Delivery(DeliveryInput { key, outcome })
      },
      | PortRequest::RecordStart { key, repo, orca_repo_id } => {
        let outcome = match ports.orca.record_start_for(&repo, &orca_repo_id) {
          | Ok(()) => DeliveryOutcome::Completed,
          | Err(error) => DeliveryOutcome::Failed(error),
        };
        RuntimeInput::Delivery(DeliveryInput { key, outcome })
      },
      | PortRequest::CheckStopStatus { key, dispatch } => check_stop_status(ports, key, dispatch),
      | other => self.execute_non_delivery(ports, other),
    }
  }

  fn execute_non_delivery(&self, ports: &mut PortBundle<'_>, request: PortRequest) -> RuntimeInput {
    match request {
      | PortRequest::CheckStartGate { repo, seq } => {
        let verdict = ports.orca.check_start_gate(&repo);
        RuntimeInput::Gate(GateInput::StartGateChecked { repo, seq, verdict })
      },
      | PortRequest::InspectWorktree { seq, repo, task, worktree } => {
        let result = ports.git.inspect_worktree(&worktree);
        RuntimeInput::Gate(GateInput::WorktreeInspected { seq, repo, task, worktree, result })
      },
      | PortRequest::Refetch(order) => refetch(ports, order),
      | PortRequest::FetchTaskSnapshot { task, request } => fetch_snapshot(ports, task, &request),
      | PortRequest::ReadConfig => RuntimeInput::Config(self.read_config()),
      | PortRequest::StartPrepared { .. }
      | PortRequest::Deliver { .. }
      | PortRequest::ReconcileStart { .. }
      | PortRequest::RecordStart { .. }
      | PortRequest::CheckStopStatus { .. } => self.execute_other(ports, request),
    }
  }
}

fn refetch(ports: &mut PortBundle<'_>, order: crate::RefetchOrder) -> RuntimeInput {
  let (result, closed_unmerged_pr) = if order.request.pr.is_none() && order.request.issues.is_empty() {
    (ports.github.fetch_repo_snapshot(&order.request.repo), None)
  } else {
    match ports.github.fetch_task_snapshot(&order.request) {
      | Ok(snapshot) => (
        Ok(crate::RepoSnapshot {
          repo: order.request.repo,
          fetch_started_at: snapshot.fetch_started_at,
          issues: snapshot.issues,
          pull_requests: snapshot.pull_request.into_iter().collect(),
        }),
        snapshot.closed_unmerged_pr,
      ),
      | Err(error) => (Err(error), None),
    }
  };
  RuntimeInput::Observation(ObservationInput::Refetched {
    delivery: order.delivery,
    generation: order.generation,
    received_seq: order.received_seq,
    result,
    closed_unmerged_pr,
  })
}

/// 1 行の配送。どこかで失敗したら配送全体を失敗として返す（各段は冪等なので再配送で最初からやり直せる）。
/// 起動した後の `record_start` の失敗だけは、起動した dispatch を失わないよう `LaunchedUnrecorded` で返す。
pub fn deliver(ports: &mut PortBundle<'_>, payload: &OutboxPayload) -> DeliveryOutcome {
  match deliver_from(ports, payload, &mut || false) {
    | Some((outcome, _)) => outcome,
    | None => DeliveryOutcome::Failed(PortError::new(crate::PortErrorKind::Unavailable, "launch interrupted")),
  }
}

/// `deliver` に、最後に呼んだ操作口の名前を添える（失敗したときはその操作口）。起動命令の段の間で `stop` が
/// 真になったら、残りの段を始めずに `None` を返す。
fn deliver_from(
  ports: &mut PortBundle<'_>,
  payload: &OutboxPayload,
  stop: &mut dyn FnMut() -> bool,
) -> Option<(DeliveryOutcome, &'static str)> {
  let (result, port) = match payload {
    | OutboxPayload::Launch(order) => return launch(ports, order, stop),
    | OutboxPayload::Interrupt(order) => {
      return Some((interrupt(ports, order, stop).unwrap_or_else(DeliveryOutcome::Failed), "orca"));
    },
    | OutboxPayload::Notice(message) => (send_notice(ports, message), "notifier"),
  };
  match result {
    | Ok(()) => Some((DeliveryOutcome::Completed, port)),
    | Err(error) => Some((DeliveryOutcome::Failed(error), port)),
  }
}

fn rollback_unstarted_requests<S: CommitSink>(
  core: &mut RuntimeCore<S>,
  clock: &dyn ClockPort,
  report: &mut DriveReport,
  requests: impl IntoIterator<Item = PortRequest>,
) {
  for request in requests {
    let key = match request {
      | PortRequest::StartPrepared { order, .. } => Some(order.launch.idempotency_key),
      | PortRequest::Deliver { key, payload } if matches!(payload.as_ref(), OutboxPayload::Interrupt(order) if order.dispatch.is_some()) => {
        Some(key)
      },
      | _ => None,
    };
    if let Some(key) = key {
      // この呼び出しは外部ポートに渡していない。未送信を確定する間は次の配送を出さない。
      core.hold_dispatch();
      let input = RuntimeInput::Delivery(DeliveryInput { key, outcome: DeliveryOutcome::Interrupted });
      let outputs = core.handle(RuntimeEnvelope { now: clock.now_secs(), input });
      report.steps += 1;
      if outputs.fatal.is_some() {
        report.fatal = outputs.fatal;
        break;
      }
    }
  }
}

fn delivery_failure(
  outcome: &DeliveryOutcome,
  port: &'static str,
  (task, epoch): (Option<crate::TaskUlid>, Option<u64>),
  started: Instant,
) -> Option<PortFailure> {
  match outcome {
    | DeliveryOutcome::Failed(error)
    | DeliveryOutcome::LocatedStopFailed { error, .. }
    | DeliveryOutcome::StopUnknown { error, .. }
    | DeliveryOutcome::HandoverLookupFailed(error)
    | DeliveryOutcome::StartHeld(error)
    | DeliveryOutcome::HandoverUnsafe(error)
    | DeliveryOutcome::LaunchedUnrecorded { error, .. } => {
      let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
      Some(PortFailure { port, kind: error.kind(), task, epoch, duration_ms })
    },
    | _ => None,
  }
}

/// 配送の対象のタスクと世代（通知はタスクに属さない）。
fn payload_target(payload: &OutboxPayload) -> (Option<crate::TaskUlid>, Option<u64>) {
  match payload {
    | OutboxPayload::Launch(order) => (Some(order.launch.task.clone()), Some(order.launch.epoch.get())),
    | OutboxPayload::Interrupt(order) => (Some(order.task.clone()), Some(order.stale_epoch.get())),
    | OutboxPayload::Notice(_) => (None, None),
  }
}

/// REV36-011：子作業ツリーは Git ポートが作り（`prepare_child_worktree`）、防護を置いてから、作った作業ツリーを
/// 既存の作業ツリーとして `start_worker` に渡す（Orca には作業ツリーを作らせない）。ゲート対象なら起動を記録する。
/// RR46-003：`start_worker` を始める前の段の間で停止を受けたら打ち切る（各段は冪等なので再起動の復旧で最初から
/// やり直せる）。起動を返した後は、起動した dispatch を失わないよう記録まで行って結果を返す。
fn launch(
  ports: &mut PortBundle<'_>,
  order: &LaunchOrder,
  stop: &mut dyn FnMut() -> bool,
) -> Option<(DeliveryOutcome, &'static str)> {
  let launch = &order.launch;
  let worktree = match &launch.worktree {
    | WorktreeAssignment::Existing(path) => return handover(ports, order, path, stop),
    | WorktreeAssignment::NewChild(plan) => match ports.git.prepare_child_worktree(plan) {
      | Ok(path) => path,
      | Err(error) => return Some((DeliveryOutcome::Failed(error), "git")),
    },
  };
  start_in_worktree(ports, order, worktree, stop)
}

fn handover(
  ports: &mut PortBundle<'_>,
  order: &LaunchOrder,
  path: &WorktreePath,
  stop: &mut dyn FnMut() -> bool,
) -> Option<(DeliveryOutcome, &'static str)> {
  let launch = &order.launch;
  // 起動後・記録前に落ちた場合、動作中の新担当自身を危険な旧担当と取り違えない。
  match ports.orca.lookup_worker(&launch.idempotency_key, None, stop) {
    | Ok(crate::WorkerLookup::Found(dispatch)) => {
      let receipt = crate::StartReceipt::found_before_start(dispatch, stop());
      return Some((
        finish_start(ports, &launch.repo, &launch.orca_repo_id, order.record_start, receipt, path.clone()),
        "orca",
      ));
    },
    | Ok(crate::WorkerLookup::Interrupted) => return Some((DeliveryOutcome::Interrupted, "orca")),
    | Err(error) => return Some((DeliveryOutcome::HandoverLookupFailed(error), "orca")),
    | Ok(crate::WorkerLookup::Absent | crate::WorkerLookup::Unconfirmed) => {},
  }
  match ports.git.inspect_worktree(path) {
    | Ok(inspection) if inspection.safe_existing_handover() => start_in_worktree(ports, order, path.clone(), stop),
    | Ok(_) => Some((
      DeliveryOutcome::HandoverUnsafe(PortError::new(
        crate::PortErrorKind::Rejected,
        "worktree no longer safe for handover",
      )),
      "git",
    )),
    | Err(error) => Some((DeliveryOutcome::HandoverUnsafe(error), "git")),
  }
}

fn start_in_worktree(
  ports: &mut PortBundle<'_>,
  order: &LaunchOrder,
  worktree: WorktreePath,
  stop: &mut dyn FnMut() -> bool,
) -> Option<(DeliveryOutcome, &'static str)> {
  let launch = &order.launch;
  if stop() {
    return None;
  }
  if let Err(error) = ports.git.install_push_guard(&worktree, &launch.task, launch.epoch) {
    return Some((DeliveryOutcome::Failed(error), "git"));
  }
  if stop() {
    return None;
  }
  let prepared = WorkerLaunch { worktree: WorktreeAssignment::Existing(worktree.clone()), ..launch.clone() };
  let Some(agent) = order.agent.as_deref() else {
    return Some((
      DeliveryOutcome::Failed(PortError::new(crate::PortErrorKind::Rejected, "missing launch agent")),
      "orca",
    ));
  };
  if let Err(error) = ports.orca.validate_prepared(&prepared, agent) {
    return Some((DeliveryOutcome::Failed(error), "orca"));
  }
  match ports.orca.lookup_worker(&launch.idempotency_key, None, stop) {
    | Ok(crate::WorkerLookup::Found(dispatch)) => {
      let receipt = crate::StartReceipt::found_before_start(dispatch, stop());
      return Some((
        finish_start(ports, &launch.repo, &launch.orca_repo_id, order.record_start, receipt, worktree),
        "orca",
      ));
    },
    | Ok(crate::WorkerLookup::Interrupted) => return Some((DeliveryOutcome::Interrupted, "orca")),
    | Err(error) if matches!(error.kind(), crate::PortErrorKind::LookupHeld(_)) => {
      return Some((DeliveryOutcome::StartHeld(error), "orca"));
    },
    | Err(error) => return Some((DeliveryOutcome::Failed(error), "orca")),
    | Ok(crate::WorkerLookup::Absent | crate::WorkerLookup::Unconfirmed) => {},
  }
  if stop() {
    return Some((DeliveryOutcome::Interrupted, "orca"));
  }
  let permitted = !order.record_start || ports.orca.check_start_gate(&launch.repo) == crate::StartGateVerdict::Allowed;
  Some((DeliveryOutcome::Prepared { worktree, permitted }, "orca"))
}

fn send_prepared(
  ports: &mut PortBundle<'_>,
  order: &LaunchOrder,
  worktree: WorktreePath,
  stop: &mut dyn FnMut() -> bool,
) -> DeliveryOutcome {
  let launch = &order.launch;
  let started = WorkerLaunch { worktree: WorktreeAssignment::Existing(worktree.clone()), ..launch.clone() };
  let Some(agent) = order.agent.as_deref() else {
    return DeliveryOutcome::Failed(PortError::new(crate::PortErrorKind::Rejected, "missing launch agent"));
  };
  let receipt = match ports.orca.start_authorized(&started, agent, stop) {
    | Ok(Some(receipt)) => receipt,
    | Ok(None) => return DeliveryOutcome::Interrupted,
    | Err(error) if error.kind() == crate::PortErrorKind::StartUnconfirmed => {
      return DeliveryOutcome::StartUnconfirmed(worktree);
    },
    | Err(error) => return DeliveryOutcome::Failed(error),
  };
  finish_start(ports, &launch.repo, &launch.orca_repo_id, order.record_start, receipt, worktree)
}

fn lookup_start(
  ports: &mut PortBundle<'_>,
  key: &crate::IdempotencyKey,
  repo: &crate::RepoId,
  orca_repo_id: &str,
  worktree: WorktreePath,
  record: bool,
  stop: &mut dyn FnMut() -> bool,
) -> DeliveryOutcome {
  match ports.orca.lookup_worker(key, None, stop) {
    | Ok(crate::WorkerLookup::Found(dispatch)) => {
      finish_start(ports, repo, orca_repo_id, record, crate::StartReceipt::Located(dispatch), worktree)
    },
    | Ok(crate::WorkerLookup::Unconfirmed) => DeliveryOutcome::StartStillUnconfirmed(Some(PortError::new(
      crate::PortErrorKind::LookupHeld(crate::LookupCause::Unconfirmed),
      "started worker not listed; absence unconfirmed",
    ))),
    | Ok(crate::WorkerLookup::Absent) => DeliveryOutcome::StartStillUnconfirmed(None),
    | Err(error) => DeliveryOutcome::StartStillUnconfirmed(Some(error)),
    | Ok(crate::WorkerLookup::Interrupted) => DeliveryOutcome::StartStillUnconfirmed(None),
  }
}

fn finish_start(
  ports: &mut PortBundle<'_>,
  repo: &crate::RepoId,
  orca_repo_id: &str,
  record: bool,
  receipt: crate::StartReceipt,
  worktree: WorktreePath,
) -> DeliveryOutcome {
  if record && let Err(error) = ports.orca.record_start_for(repo, orca_repo_id) {
    return DeliveryOutcome::LaunchedUnrecorded { receipt, worktree, error };
  }
  DeliveryOutcome::Launched { receipt, worktree }
}

/// dispatch が未記録なら旧担当の Run と起動キーを照合してから停止する。
/// `stop_unknown` は `DeliveryOutcome::StopUnknown` として返し、再停止せず `worker-show` 監視へ切り替える。
fn interrupt(
  ports: &mut PortBundle<'_>,
  order: &InterruptOrder,
  stop: &mut dyn FnMut() -> bool,
) -> Result<DeliveryOutcome, PortError> {
  match &order.dispatch {
    | Some(dispatch) => stop_known_dispatch(ports, dispatch, order.lookup_run.is_some()),
    | None => interrupt_by_lookup(ports, order, stop),
  }
}

fn stop_known_dispatch(
  ports: &mut PortBundle<'_>,
  dispatch: &crate::DispatchId,
  from_old_run: bool,
) -> Result<DeliveryOutcome, PortError> {
  match ports.orca.stop_worker(dispatch) {
    | Ok(()) => Ok(DeliveryOutcome::Completed),
    | Err(error) if error.kind() == crate::PortErrorKind::StopUnknown => {
      Ok(DeliveryOutcome::StopUnknown { dispatch: dispatch.clone(), error })
    },
    | Err(error) if from_old_run => Ok(DeliveryOutcome::LocatedStopFailed { dispatch: dispatch.clone(), error }),
    | Err(error) => Err(error),
  }
}

fn interrupt_by_lookup(
  ports: &mut PortBundle<'_>,
  order: &InterruptOrder,
  stop: &mut dyn FnMut() -> bool,
) -> Result<DeliveryOutcome, PortError> {
  let key = crate::outbox::spawn_key(&order.repo, &order.task, order.stale_epoch)
    .map_err(|error| PortError::new(crate::PortErrorKind::Malformed, &error.to_string()))?;
  match ports.orca.lookup_worker(&key, order.lookup_run.as_deref(), stop)? {
    | crate::WorkerLookup::Found(dispatch) => Ok(DeliveryOutcome::StopTargetLocated { dispatch }),
    | crate::WorkerLookup::Absent => Ok(DeliveryOutcome::Completed),
    | crate::WorkerLookup::Unconfirmed => Err(PortError::new(
      crate::PortErrorKind::LookupHeld(crate::LookupCause::Unconfirmed),
      "absence of the previous worker unconfirmed",
    )),
    | crate::WorkerLookup::Interrupted => {
      Err(PortError::new(crate::PortErrorKind::Unavailable, "interrupt lookup interrupted"))
    },
  }
}

fn check_stop_status(
  ports: &mut PortBundle<'_>,
  key: crate::IdempotencyKey,
  dispatch: crate::DispatchId,
) -> RuntimeInput {
  let outcome = match ports.orca.is_worker_exited(&dispatch) {
    | Ok(true) => DeliveryOutcome::Completed,
    | Ok(false) | Err(_) => DeliveryOutcome::StopStillUnknown { dispatch },
  };
  RuntimeInput::Delivery(DeliveryInput { key, outcome })
}

fn fetch_snapshot(
  ports: &mut PortBundle<'_>,
  task: Option<crate::TaskUlid>,
  request: &crate::TaskSnapshotRequest,
) -> RuntimeInput {
  match ports.github.fetch_task_snapshot(request) {
    | Ok(snapshot) => {
      RuntimeInput::Observation(ObservationInput::TaskSnapshotFetched { repo: request.repo.clone(), task, snapshot })
    },
    | Err(error) => {
      RuntimeInput::Observation(ObservationInput::FetchFailed { repo: request.repo.clone(), task, error })
    },
  }
}

fn send_notice(ports: &mut PortBundle<'_>, message: &LieutenantMessage) -> Result<(), PortError> {
  ports.notifier.deliver(message)
}
