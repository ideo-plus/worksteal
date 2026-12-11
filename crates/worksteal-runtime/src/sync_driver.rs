//! 同期ドライバ：核の要求をポートの借用の束で順に実行し、結果を入力として核へ戻す。
//!
//! 試験・MBT・クラッシュ再起動の PBT が共通に使う。3e の常駐デーモンはスレッドで同じことをする。

use std::collections::VecDeque;
use std::path::PathBuf;

use worksteal_domain::TimestampSecs;

mod drive_report;

pub use drive_report::DriveReport;

use crate::{
  CommitSink, ConfigInput, DeliveryInput, DeliveryOutcome, EnvSnapshot, FatalError, GateInput, InterruptOrder,
  LaunchOrder, LieutenantMessage, ObservationInput, OutboxPayload, PortBundle, PortError, PortRequest, RuntimeCore,
  RuntimeEnvelope, RuntimeInput, WorkerLaunch, WorktreeAssignment, read_config_bounded,
};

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

  /// 入力を 1 つ処理し、出た要求を実行して結果を核へ戻すことを、要求がなくなるまで繰り返す（時刻は同じ）。
  /// 上限に達した時点で処理していない入力（実行済みの要求の結果を含む）が残っていれば、捨てずに
  /// `FatalError::StepLimitExceeded` を返す（配送中の行は再起動の復旧で出し直す）。
  pub fn drive<S: CommitSink>(
    &self,
    core: &mut RuntimeCore<S>,
    ports: &mut PortBundle<'_>,
    envelope: RuntimeEnvelope,
  ) -> DriveReport {
    let now = envelope.now;
    let mut queue = VecDeque::from([envelope.input]);
    let mut report = DriveReport::default();
    while let Some(input) = queue.pop_front() {
      if report.steps >= self.step_limit {
        report.fatal = Some(FatalError::StepLimitExceeded { pending: queue.len().saturating_add(1) });
        return report;
      }
      report.steps += 1;
      let outputs = core.handle(RuntimeEnvelope { now, input });
      report.replies.extend(outputs.replies);
      if outputs.fatal.is_some() {
        report.fatal = outputs.fatal;
        return report;
      }
      queue.extend(outputs.requests.into_iter().map(|request| self.execute(ports, request, now)));
    }
    report
  }

  /// 要求を 1 つ実行し、核へ戻す入力を返す。
  pub fn execute(&self, ports: &mut PortBundle<'_>, request: PortRequest, now: TimestampSecs) -> RuntimeInput {
    match request {
      | PortRequest::Deliver { key, payload } => {
        let outcome = deliver(ports, &payload);
        RuntimeInput::Delivery(DeliveryInput { key, outcome })
      },
      | PortRequest::RecordStart { key, repo } => {
        let outcome = match ports.orca.record_start(&repo) {
          | Ok(()) => DeliveryOutcome::Completed,
          | Err(error) => DeliveryOutcome::Failed(error),
        };
        RuntimeInput::Delivery(DeliveryInput { key, outcome })
      },
      | PortRequest::CheckStartGate { repo, seq } => {
        let verdict = ports.orca.check_start_gate(&repo);
        RuntimeInput::Gate(GateInput::StartGateChecked { repo, seq, verdict })
      },
      | PortRequest::InspectWorktree { repo, task, worktree } => {
        let result = ports.git.inspect_worktree(&worktree);
        RuntimeInput::Gate(GateInput::WorktreeInspected { repo, task, result })
      },
      | PortRequest::FetchTaskSnapshot { task, request } => match ports.github.fetch_task_snapshot(&request) {
        | Ok(snapshot) => {
          RuntimeInput::Observation(ObservationInput::TaskSnapshotFetched { repo: request.repo, task, snapshot })
        },
        | Err(error) => RuntimeInput::Observation(ObservationInput::FetchFailed { repo: request.repo, task, error }),
      },
      | PortRequest::ReadConfig => {
        let _ = now;
        match read_config_bounded(&self.config_path) {
          | Ok(bytes) => RuntimeInput::Config(ConfigInput::ConfigRead { bytes, env: self.env.clone() }),
          | Err(violation) => RuntimeInput::Config(ConfigInput::ConfigReadFailed { violation }),
        }
      },
    }
  }
}

/// 1 行の配送。どこかで失敗したら配送全体を失敗として返す（各段は冪等なので再配送で最初からやり直せる）。
/// 起動した後の `record_start` の失敗だけは、起動した dispatch を失わないよう `LaunchedUnrecorded` で返す。
pub fn deliver(ports: &mut PortBundle<'_>, payload: &OutboxPayload) -> DeliveryOutcome {
  let result = match payload {
    | OutboxPayload::Launch(order) => return launch(ports, order),
    | OutboxPayload::Interrupt(order) => interrupt(ports, order),
    | OutboxPayload::Notice(message) => send_notice(ports, message),
  };
  match result {
    | Ok(()) => DeliveryOutcome::Completed,
    | Err(error) => DeliveryOutcome::Failed(error),
  }
}

/// REV36-011：子作業ツリーは Git ポートが作り（`prepare_child_worktree`）、防護を置いてから、作った作業ツリーを
/// 既存の作業ツリーとして `start_worker` に渡す（Orca には作業ツリーを作らせない）。ゲート対象なら起動を記録する。
fn launch(ports: &mut PortBundle<'_>, order: &LaunchOrder) -> DeliveryOutcome {
  let launch = &order.launch;
  let worktree = match &launch.worktree {
    | WorktreeAssignment::Existing(path) => path.clone(),
    | WorktreeAssignment::NewChild(plan) => match ports.git.prepare_child_worktree(plan) {
      | Ok(path) => path,
      | Err(error) => return DeliveryOutcome::Failed(error),
    },
  };
  if let Err(error) = ports.git.install_push_guard(&worktree, &launch.task, launch.epoch) {
    return DeliveryOutcome::Failed(error);
  }
  let started = WorkerLaunch { worktree: WorktreeAssignment::Existing(worktree.clone()), ..launch.clone() };
  let dispatch = match ports.orca.start_worker(&started) {
    | Ok(dispatch) => dispatch,
    | Err(error) => return DeliveryOutcome::Failed(error),
  };
  if order.record_start
    && let Err(error) = ports.orca.record_start(&launch.repo)
  {
    return DeliveryOutcome::LaunchedUnrecorded { dispatch, worktree, error };
  }
  DeliveryOutcome::Launched { dispatch, worktree }
}

/// 起動を確認できていない旧担当には止める相手がいない（成功として扱う）。
fn interrupt(ports: &mut PortBundle<'_>, order: &InterruptOrder) -> Result<(), PortError> {
  match &order.dispatch {
    | Some(dispatch) => ports.orca.stop_worker(dispatch),
    | None => Ok(()),
  }
}

fn send_notice(ports: &mut PortBundle<'_>, message: &LieutenantMessage) -> Result<(), PortError> {
  ports.notifier.deliver(message)
}
