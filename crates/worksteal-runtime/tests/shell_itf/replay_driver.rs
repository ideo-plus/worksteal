//! Shell 専用 ITF リプレイドライバ（`HarnessMirror` / `TraceReplay` とは独立）。
//!
//! 既存の `ItfTrace`・`ItfState`・`ItfValue` と `mbt::actionTaken` / `mbt::nondetPicks`（および `.steps.json`）
//! を再利用し、偽 Orca（同期点・模擬時計・実照合）と実 SQLite（再オープン含む）に対して 1 ステップずつ再生・照合する。

use std::collections::BTreeMap;

use worksteal_domain::{IssueNumber, PriorityTier, RequestedAction, RestrictedAction, TimestampSecs, WorktreeState};
use worksteal_runtime::{
  ControlInput, ControlReply, IdempotencyKey, OrcaCliAdapter, ReportControl, RetrySchedule, RuntimeInput,
  StartupOutcome, TaskControl, TaskUlid, TimerInput, WorktreeInspection, WorktreePath,
};

use crate::action_map::{ExternalFact, ShellAction, StepEntry, decode_action, decode_step_entry};
use crate::expected_state::{ShellExpectedState, ShellKnowledge};
use crate::fake_orca_env::{ALPHA, FakeOrcaSyncEnv, InflightLaunchRound, RecordCmd, SqliteDispatchRow, SyncEvent};
use crate::fault_injection::ShellFaultMode;
use crate::itf_state::ItfState;
use crate::itf_trace::ItfTrace;
use crate::observation::{ShellObservation, compare_expected_observed};

type ReopenedTriple = (u64, u64, u64);

struct SqliteObservation {
  readable: bool,
  error: Option<String>,
  committed_gens: Vec<u64>,
  latest_commit: Option<ReopenedTriple>,
  unconfirmed_key: Option<u64>,
  unconfirmed_retryable: bool,
  persisted_unconfirmed_key: Option<u64>,
  operator_confirmed_not_started: bool,
  stop_unknown_active: bool,
  stop_confirmed_exited: bool,
  stop_unconfirmed_delivered_count: usize,
}

/// Shell 境界 ITF リプレイドライバ。
pub struct ShellItfReplayDriver {
  env: FakeOrcaSyncEnv,
  fault: ShellFaultMode,
  task: Option<TaskUlid>,
  /// 論理世代（1, 2）→ 実装の `FencingEpoch` 値。
  gen_to_epoch: BTreeMap<u64, u64>,
  /// 論理世代（1, 2）→ 偽 Orca 履歴の冪等印文字列。
  gen_to_marker: BTreeMap<u64, String>,
  /// 論理世代（1, 2）→ 実 SQLite の `outbox_entries.idempotency_key`。
  gen_to_idempotency_key: BTreeMap<u64, String>,
  /// 現在進行中の論理世代。
  active_gen: u64,
  /// 実 `OrcaCliAdapter::reconcile_worker` / `OrcaPort` 照合で得た旧 Run 知識。
  observed_old_run_knowledge: ShellKnowledge,
  /// 同一 `SyncDriver::drive_until` ラウンドで一時停止中のハンドル。
  inflight: Option<InflightLaunchRound>,
  /// `inflight` が `task-list-entered` で一時停止中か（`false` なら `requested`）。
  inflight_at_task_list: bool,
  /// `inflight` ラウンド開始時点の `calls` 行数（同ラウンドの呼び出し列検証用）。
  calls_len_at_inflight_start: usize,
  /// 現ステップで `requestStop` を実際に受信・伝達したか。
  stop_requested: bool,
  /// `worker-start` 開始後に停止要求を受けたか。
  stop_during_worker_start: bool,
  /// `finishStopPreservingUnconfirmed` で永続保持停止に入り、未確定キー観測対象か。
  unconfirmed_stop_preserved: bool,
  /// DB 確定前再起動時の外部実起動有無。
  pre_commit_restart_started: Option<bool>,
  /// DB 確定前再起動の複数回をまたいだ再配送累計。
  cumulative_redelivery_before_commit: u64,
  /// 直近の DB 確定前再起動時点の偽 Orca 要求数。
  requests_at_last_pre_commit_restart: Option<u64>,
  /// 直近の印不可視保留照合で `outbox_entries.attempts` が増えた差分（`REQ-WS-033` 検証用）。
  unconfirmed_attempt_delta_on_hold: u64,
  /// `task-list` 中の停止（`abortBeforeWorkerStart`）前後で `outbox_entries.attempt` が増えた差分（`REQ-WS-033` 検証用）。
  attempt_delta_on_pre_start_stop: u64,
  /// DB 確定時点の偽 Orca 総要求数。
  total_requests_at_commit: Option<u64>,
  /// 停止／再起動後に SQLite を再オープンして読み出した `(gen, dispatch_gen, key_gen)`。
  reopened_snapshot: Option<ReopenedTriple>,
  /// 再起動をまたいで累計する旧世代拒否件数（実 `stale_epoch_rejections` の差分累計）。
  cumulative_late_old_rejected: u64,
  /// `ObserveStopUnknown` 完了時点のモック Orca `calls` 行数（以降の `stop` / `show` 集計起点）。
  calls_len_at_stop_unknown: Option<usize>,
  /// `stop_unknown` 監視で終了確認が完了した時点のモック Orca `calls` 行数（以降の Run 照合 `show` を除外する終端）。
  calls_len_at_stop_exited: Option<usize>,
  /// `seedUnknownOldLaunch` により旧 Run 切替シナリオへ入ったか（`false` のときは同一 Run のまま再割当する）。
  old_run_seeded: bool,
}

impl ShellItfReplayDriver {
  /// 新しいリプレイドライバを構築する。
  pub fn new(fault: ShellFaultMode) -> Result<Self, String> {
    Ok(Self {
      env: FakeOrcaSyncEnv::new()?,
      fault,
      task: None,
      gen_to_epoch: BTreeMap::new(),
      gen_to_marker: BTreeMap::new(),
      gen_to_idempotency_key: BTreeMap::new(),
      active_gen: 1,
      observed_old_run_knowledge: ShellKnowledge::NotStarted,
      inflight: None,
      inflight_at_task_list: false,
      calls_len_at_inflight_start: 0,
      stop_requested: false,
      stop_during_worker_start: false,
      unconfirmed_stop_preserved: false,
      pre_commit_restart_started: None,
      cumulative_redelivery_before_commit: 0,
      requests_at_last_pre_commit_restart: None,
      unconfirmed_attempt_delta_on_hold: 0,
      attempt_delta_on_pre_start_stop: 0,
      total_requests_at_commit: None,
      reopened_snapshot: None,
      cumulative_late_old_rejected: 0,
      calls_len_at_stop_unknown: None,
      calls_len_at_stop_exited: None,
      old_run_seeded: false,
    })
  }

  /// `mbt::actionTaken` / `mbt::nondetPicks` を持つ ITF トレースを再生する。
  pub fn replay(&mut self, trace_name: &str, trace: &ItfTrace) -> Result<usize, String> {
    let init_state = trace.states.first().ok_or_else(|| format!("{trace_name}: empty ITF trace"))?;
    let init_expected = ShellExpectedState::from_itf(init_state)?;
    compare_expected_observed(&format!("{trace_name}#0(init)"), &init_expected, &self.observe())?;

    for (index, state) in trace.states.iter().enumerate().skip(1) {
      let step_label = format!("{trace_name}#{index}");
      if matches!(state, ItfState::Disabled) {
        return Err(format!("{step_label}: disabled ITF state encountered in Shell replay"));
      }
      let expected = ShellExpectedState::from_itf(state).map_err(|e| format!("{step_label}: {e}"))?;
      let action =
        decode_action(state, expected.current_gen, expected.external_fact, expected.last_restart_found_running)
          .map_err(|e| format!("{step_label}: {e}"))?;
      self.apply_action(action).map_err(|e| format!("{step_label} ({action:?}): {e}"))?;
      compare_expected_observed(&step_label, &expected, &self.observe())?;
    }
    Ok(trace.states.len().saturating_sub(1))
  }

  /// `quint test --out-itf` の実 ITF と `.steps.json` の組を 1:1 で再生する。
  pub fn replay_with_steps(
    &mut self,
    trace_name: &str,
    trace: &ItfTrace,
    steps: &[StepEntry],
  ) -> Result<usize, String> {
    if trace.states.len() != steps.len() + 1 {
      return Err(format!("{trace_name}: {} states for {} steps", trace.states.len(), steps.len()));
    }
    let init_expected = ShellExpectedState::from_itf(&trace.states[0])?;
    compare_expected_observed(&format!("{trace_name}#0(init)"), &init_expected, &self.observe())?;

    for (index, step) in steps.iter().enumerate() {
      let step_label = format!("{trace_name}#{}", index + 1);
      if step.expect_fail {
        return Err(format!("{step_label}: unexpected .fail() step in positive scenario replay"));
      }
      let action = decode_step_entry(step).map_err(|e| format!("{step_label}: {e}"))?;
      let expected =
        ShellExpectedState::from_itf(&trace.states[index + 1]).map_err(|e| format!("{step_label}: {e}"))?;
      self.apply_action(action).map_err(|e| format!("{step_label} ({action:?}): {e}"))?;
      compare_expected_observed(&step_label, &expected, &self.observe())?;
    }
    Ok(steps.len())
  }

  fn apply_action(&mut self, action: ShellAction) -> Result<(), String> {
    self.unconfirmed_attempt_delta_on_hold = 0;
    self.attempt_delta_on_pre_start_stop = 0;
    match action {
      | ShellAction::SeedUnknownOldLaunch(_)
      | ShellAction::HoldUnknownStart
      | ShellAction::ReconcileOldRun
      | ShellAction::OperatorConfirmNotStarted
      | ShellAction::ObserveStopUnknown
      | ShellAction::MonitorStopUnknown(_)
      | ShellAction::AllowReassign
      | ShellAction::BeginTaskList(_)
      | ShellAction::RequestStart(_)
      | ShellAction::ResolveExternalStart(_)
      | ShellAction::CommitDeliveryToDb(_)
      | ShellAction::DeliverLateOldResult(_) => self.apply_delivery_action(action),
      | _ => self.apply_lifecycle_action(action),
    }
  }

  fn apply_delivery_action(&mut self, action: ShellAction) -> Result<(), String> {
    match action {
      | ShellAction::SeedUnknownOldLaunch(fact) => self.seed_unknown_old_launch(fact),
      | ShellAction::HoldUnknownStart => self.hold_unknown_start(),
      | ShellAction::ReconcileOldRun => self.reconcile_old_run(),
      | ShellAction::OperatorConfirmNotStarted => self.operator_confirm_not_started(),
      | ShellAction::ObserveStopUnknown => self.observe_stop_unknown(),
      | ShellAction::MonitorStopUnknown(exited_now) => self.monitor_stop_unknown(exited_now),
      | ShellAction::AllowReassign => self.allow_reassign(),
      | ShellAction::BeginTaskList(generation) => self.begin_task_list(generation),
      | ShellAction::RequestStart(generation) => self.request_start(generation),
      | ShellAction::ResolveExternalStart(generation) => self.resolve_external_start(generation),
      | ShellAction::CommitDeliveryToDb(generation) => self.commit_delivery_to_db(generation),
      | ShellAction::DeliverLateOldResult(old_gen) => self.deliver_late_old_result(old_gen),
      | other => Err(format!("unexpected delivery action: {other:?}")),
    }
  }

  fn apply_lifecycle_action(&mut self, action: ShellAction) -> Result<(), String> {
    match action {
      | ShellAction::RestartBeforeDbCommit(started) => self.restart_before_db_commit(started),
      | ShellAction::RestartAfterExternalOutcomeBeforeDbCommit => self.restart_after_outcome_before_db_commit(),
      | ShellAction::ReconcilePendingCommit(marker_visible) => self.reconcile_pending_commit(marker_visible),
      | ShellAction::RestartAfterDbCommit => self.restart_after_db_commit(),
      | ShellAction::RequestStop => self.request_stop(),
      | ShellAction::AbortBeforeWorkerStart => self.abort_before_worker_start(),
      | ShellAction::FinishStopAfterCommit => self.finish_stop_after_commit(),
      | ShellAction::FinishStopPreservingUnconfirmed => self.finish_stop_preserving_unconfirmed(),
      | ShellAction::RestartFromStoppedUnconfirmed(started) => self.restart_from_stopped_unconfirmed(started),
      | ShellAction::ReopenDbAfterStop => self.reopen_db_after_stop(),
      | other => Err(format!("unexpected lifecycle action: {other:?}")),
    }
  }

  fn ensure_task_enqueued(&mut self) -> Result<TaskUlid, String> {
    if let Some(existing) = &self.task {
      return Ok(existing.clone());
    }
    let issue = IssueNumber::new(51).map_err(|e| format!("issue: {e:?}"))?;
    let control = ControlInput::Task(TaskControl::Enqueue {
      repo: FakeOrcaSyncEnv::repo_id()?,
      linked_issues: vec![issue],
      parent_issue: None,
      blocked_by_issues: Vec::new(),
      priority: PriorityTier::Normal,
    });
    let config_path = self.env.config_path();
    let now = self.env.now;
    let core = self.env.core.as_mut().ok_or_else(|| "core missing".to_string())?;
    let mut orca = worksteal_runtime::FakeOrca::new();
    let driver = worksteal_runtime::SyncDriver::new(config_path, FakeOrcaSyncEnv::env_snapshot());
    let mut ports = worksteal_runtime::PortBundle {
      github: &mut self.env.github,
      orca: &mut orca,
      git: &mut self.env.git,
      host: &mut self.env.host,
      notifier: &mut self.env.notifier,
    };
    let clock = worksteal_runtime::FakeClock::new(TimestampSecs::new(now));
    let report = driver.drive(core, &mut ports, &clock, RuntimeInput::Control(control));
    let [ControlReply::Enqueued(task)] = report.replies.as_slice() else {
      return Err(format!("enqueue failed: {:?}", report.replies));
    };
    self.task = Some(task.clone());
    Ok(task.clone())
  }

  fn register_gen_marker(&mut self, generation: u64, task: &TaskUlid, epoch: u64) -> Result<IdempotencyKey, String> {
    let raw = format!("spawn:{ALPHA}:{task}:{epoch}");
    let key = IdempotencyKey::parse(&raw).map_err(|e| format!("idempotency key: {e:?}"))?;
    self.gen_to_epoch.insert(generation, epoch);
    self.gen_to_marker.insert(generation, OrcaCliAdapter::idempotency_marker(&key));
    self.gen_to_idempotency_key.insert(generation, raw);
    Ok(key)
  }

  fn observe_old_run_via_adapter(&mut self) -> Result<(), String> {
    let raw_key = self.gen_to_idempotency_key.get(&1).cloned().ok_or_else(|| "missing gen=1 key".to_string())?;
    let key = IdempotencyKey::parse(&raw_key).map_err(|e| format!("idempotency key: {e:?}"))?;
    self.observed_old_run_knowledge = self.env.reconcile_old_run_via_adapter(&key)?;
    Ok(())
  }

  fn seed_unknown_old_launch(&mut self, fact: ExternalFact) -> Result<(), String> {
    self.old_run_seeded = true;
    let task = self.ensure_task_enqueued()?;
    self.active_gen = 1;
    self.stop_requested = false;
    self.env.reset_sim_clock()?;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("hidden", true)?;
    self.env.set_flag("defer-outcome", false)?;
    match fact {
      | ExternalFact::NotStarted => {
        self.env.set_flag("fail-start", true)?;
        self.env.set_flag("lose", false)?;
        self.env.set_old_worker_verdict("unknown")?;
      },
      | ExternalFact::Running => {
        self.env.set_flag("fail-start", false)?;
        self.env.set_flag("lose", true)?;
        self.env.set_old_worker_verdict("live")?;
      },
      | ExternalFact::Exited => {
        self.env.set_flag("fail-start", false)?;
        self.env.set_flag("lose", true)?;
        self.env.set_old_worker_verdict("exited")?;
      },
    }
    let _ = self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), None)?;
    self.env.set_flag("fail-start", false)?;
    self.env.set_flag("lose", false)?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let first = rows.first().ok_or_else(|| "seeded launch missing dispatch row".to_string())?;
    let key = self.register_gen_marker(1, &task, first.epoch)?;
    if matches!(fact, ExternalFact::Running | ExternalFact::Exited) {
      self.env.write_listing_marker(&key)?;
      self.env.set_flag("marked", true)?;
    }
    // 旧 Run 照合（reconcileOldRun）を実行するまでは旧 Run の状態が未確定であることを偽 Orca 側へ設定し、
    // 実アダプタ照合経路で `Unknown` を実測する。
    self.env.set_flag("old-run-unreconciled", true)?;
    self.observe_old_run_via_adapter()
  }

  fn hold_unknown_start(&mut self) -> Result<(), String> {
    self.env.advance_clock(60);
    let _ = self.env.boot_and_restart()?;
    // 保留後も固定値ではなく偽 Orca の実照合経路（OrcaCliAdapter::reconcile_worker）から判定を実測する。
    self.observe_old_run_via_adapter()
  }

  fn reconcile_old_run(&mut self) -> Result<(), String> {
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("hidden", false)?;
    self.observe_old_run_via_adapter()
  }

  fn operator_confirm_not_started(&mut self) -> Result<(), String> {
    let raw_key = self.gen_to_idempotency_key.get(&1).cloned().ok_or_else(|| "missing gen=1 key".to_string())?;
    let key = IdempotencyKey::parse(&raw_key).map_err(|e| format!("idempotency key: {e:?}"))?;
    self.env.confirm_not_started_via_store(&key)
  }

  fn observe_stop_unknown(&mut self) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.env.set_flag("stop-unknown", true)?;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("hidden", false)?;
    self.env.set_old_worker_verdict("live")?;
    let escalate = ControlInput::Task(TaskControl::RequestRestricted {
      repo: FakeOrcaSyncEnv::repo_id()?,
      task,
      action: RequestedAction::Restricted(RestrictedAction::ForcePush),
    });
    let _ = self.env.drive(RuntimeInput::Control(escalate), None)?;
    self.calls_len_at_stop_unknown = Some(self.env.read_calls()?.lines().count());
    self.calls_len_at_stop_exited = None;
    Ok(())
  }

  fn monitor_stop_unknown(&mut self, exited_now: bool) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.env.set_flag("hidden", true)?;
    if exited_now {
      self.env.set_old_worker_verdict("exited")?;
    }
    self.env.advance_clock(RetrySchedule::MAX_BACKOFF_SECS);
    let _ = self.env.drive(RuntimeInput::Timer(TimerInput::OutboxDue), None)?;
    self.env.set_flag("hidden", false)?;
    if self.env.read_sqlite_shell_flags(&task)?.stop_confirmed_exited && self.calls_len_at_stop_exited.is_none() {
      self.calls_len_at_stop_exited = Some(self.env.read_calls()?.lines().count());
    }
    Ok(())
  }

  fn is_operator_confirmed_in_sqlite(&self) -> bool {
    self
      .task
      .as_ref()
      .and_then(|task| self.env.read_sqlite_shell_flags(task).ok())
      .is_some_and(|flags| flags.operator_confirmed_not_started)
  }

  fn allow_reassign(&mut self) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.env.set_flag("stop-unknown", false)?;
    self.env.set_flag("hidden", false)?;
    // 旧 Run シナリオのみ `acknowledge_orca_run` による Run 切替（`run_clock` → `run_clock_2`）を通し、
    // 同一 Run 再起動シナリオ（例: 2d）では Run を変更せず `run_clock` のまま再割当する。
    let acknowledged = if self.old_run_seeded {
      self.env.acknowledge_old_run_via_store("run_clock_2")?
    } else {
      if self.env.current_run != "run_clock" {
        return Err(format!("same-run allow_reassign expected run_clock, got {}", self.env.current_run));
      }
      Vec::new()
    };
    let _ = self.env.boot_and_restart()?;
    if acknowledged.iter().any(|row| row.record_start_pending) {
      self.env.set_flag("gate-down", false)?;
      self.env.advance_clock(60);
      let _ = self.env.drive(RuntimeInput::Timer(TimerInput::OutboxDue), None)?;
    }
    let escalate = ControlInput::Task(TaskControl::RequestRestricted {
      repo: FakeOrcaSyncEnv::repo_id()?,
      task: task.clone(),
      action: RequestedAction::Restricted(RestrictedAction::ForcePush),
    });
    let _ = self.env.drive(RuntimeInput::Control(escalate), None)?;
    if self.is_operator_confirmed_in_sqlite()
      && let Some(&epoch) = self.gen_to_epoch.get(&1)
    {
      let interrupt_key =
        IdempotencyKey::parse(&format!("interrupt:{ALPHA}:{task}:{epoch}")).map_err(|e| format!("key: {e:?}"))?;
      let _ = self.env.confirm_not_started_via_store(&interrupt_key);
      let _ = self.env.boot_and_restart()?;
    }
    let recover = ControlInput::Task(TaskControl::RecoverEscalated { repo: FakeOrcaSyncEnv::repo_id()?, task });
    let _ = self.env.drive(RuntimeInput::Control(recover), None)?;
    if self.is_operator_confirmed_in_sqlite() {
      let pause = ControlInput::Pool(worksteal_runtime::PoolControl::Pause { repo: FakeOrcaSyncEnv::repo_id()? });
      let _ = self.env.drive(RuntimeInput::Control(pause), None)?;
    }
    self.env.advance_clock(3600);
    let _ = self.env.drive(RuntimeInput::Timer(TimerInput::CooldownSweep), None)?;
    self.register_clean_worktree_inspections();
    self.stop_requested = false;
    self.stop_during_worker_start = false;
    self.unconfirmed_stop_preserved = false;
    self.pre_commit_restart_started = None;
    self.cumulative_redelivery_before_commit = 0;
    self.requests_at_last_pre_commit_restart = None;
    self.active_gen = 2;
    Ok(())
  }

  fn register_clean_worktree_inspections(&mut self) {
    let clean = WorktreeInspection {
      state: WorktreeState::NoPrClean,
      unpushed_safe: true,
      inspected_at: TimestampSecs::new(self.env.now),
      pushed_branch: None,
    };
    if let Ok(db) =
      rusqlite::Connection::open_with_flags(self.env.db_path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
      && let Ok(mut stmt) = db.prepare("SELECT worktree_path FROM worker_dispatches WHERE worktree_path IS NOT NULL")
      && let Ok(iter) = stmt.query_map([], |r| r.get::<_, String>(0))
    {
      for raw in iter.filter_map(Result::ok) {
        if let Ok(path) = WorktreePath::parse(std::path::Path::new(&raw)) {
          self.env.git.set_inspection(path, clean.clone());
        }
      }
    }
  }

  fn begin_task_list(&mut self, generation: u64) -> Result<(), String> {
    if self.inflight.is_some() {
      return Err(format!("beginTaskList({generation}) called while another inflight round is still active"));
    }
    let _task = self.ensure_task_enqueued()?;
    self.active_gen = generation;
    self.stop_requested = false;
    self.stop_during_worker_start = false;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("fail-start", false)?;
    self.env.set_flag("lose", false)?;
    self.env.set_flag("hidden", true)?;
    self.env.set_flag("defer-outcome", false)?;
    self.env.set_flag("gate-down", false)?;
    if self.is_operator_confirmed_in_sqlite() && generation == 2 {
      let resume = ControlInput::Pool(worksteal_runtime::PoolControl::Resume { repo: FakeOrcaSyncEnv::repo_id()? });
      let _ = self.env.drive(RuntimeInput::Control(resume), None)?;
    }
    if generation == 2 {
      let _ = self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), None)?;
    }
    self.env.reset_sim_clock()?;
    self.calls_len_at_inflight_start = self.env.read_calls()?.lines().count();
    let round =
      self.env.start_inflight_launch(generation, RuntimeInput::Timer(TimerInput::ScheduleRound), true, self.fault)?;
    self.inflight = Some(round);
    self.inflight_at_task_list = true;
    Ok(())
  }

  fn request_start(&mut self, generation: u64) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.active_gen = generation;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("gate-down", false)?;
    self.env.set_flag("hidden", true)?;
    if let Some(round) = self.inflight.as_mut() {
      if round.generation != generation {
        return Err(format!(
          "request_start generation mismatch: inflight={}, requested={generation}",
          round.generation
        ));
      }
      round.send_fifo_cmd("proceed")?;
      round.wait_event(&SyncEvent::Fifo("requested".to_string()))?;
      self.inflight_at_task_list = false;
    } else {
      return Err(format!("request_start({generation}) called without active task-list round"));
    }
    let rows = self.env.read_sqlite_committed(&task)?;
    let latest = rows.last().ok_or_else(|| "request_start missing dispatch row".to_string())?;
    let key = self.register_gen_marker(generation, &task, latest.epoch)?;
    self.env.write_listing_marker(&key)?;
    Ok(())
  }

  fn resolve_external_start(&mut self, generation: u64) -> Result<(), String> {
    let round = self.inflight.as_mut().ok_or_else(|| "resolve_external_start without inflight launch".to_string())?;
    if round.generation != generation {
      return Err(format!(
        "resolve_external_start generation mismatch: inflight={}, requested={generation}",
        round.generation
      ));
    }
    round.send_fifo_cmd("resolve")?;
    // 偽 Orca が成功応答（dispatchId）を返し、実 `OrcaCliAdapter::start_worker_until` を経由して
    // `SyncDriver` が結果を受信し、`record_start` 境界（DB 確定前）へ到達したことを同期確認する。
    round.wait_event(&SyncEvent::OutcomeReceived)
  }

  fn commit_delivery_to_db(&mut self, generation: u64) -> Result<(), String> {
    self.env.set_flag("gate-down", false)?;
    self.env.set_flag("hidden", false)?;
    if let Some(round) = self.inflight.take() {
      let interrupted = self.env.finish_inflight_via_record(round, RecordCmd::Commit)?;
      if self.stop_during_worker_start {
        if !interrupted {
          return Err("Scenario 5 expected same-round drive_until to observe stop interruption".to_string());
        }
        let all_calls = self.env.read_calls()?;
        let round_calls: Vec<&str> = all_calls.lines().skip(self.calls_len_at_inflight_start).collect();
        if round_calls != ["list", "start", "record"] {
          return Err(format!(
            "Scenario 5 expected same-round [list, start, record] without ReconcileStart; got {round_calls:?}"
          ));
        }
        let elapsed = self.env.read_sim_clock()?;
        if elapsed != 147 {
          return Err(format!("Scenario 5 expected sim clock 147 after list+start+record, got {elapsed}"));
        }
      }
    } else {
      self.env.set_flag("marked", true)?;
      self.env.reset_sim_clock()?;
      self.env.advance_clock(RetrySchedule::MAX_BACKOFF_SECS);
      let _ = self.env.drive(RuntimeInput::Timer(TimerInput::OutboxDue), None)?;
    }
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let epoch = self.gen_to_epoch.get(&generation).copied().ok_or_else(|| format!("unknown gen {generation}"))?;
    let committed = rows.iter().find(|r| {
      !r.acknowledged_old_run
        && r.epoch == epoch
        && r.dispatch_id.is_some()
        && r.outbox_status.as_deref() == Some("delivered")
    });
    if committed.is_none() {
      return Err(format!("SQLite commit missing for gen={generation} (epoch={epoch})"));
    }
    self.unconfirmed_stop_preserved = false;
    let history = self.env.read_orca_history(&self.gen_to_marker)?;
    self.total_requests_at_commit = Some(history.requests.values().sum());
    Ok(())
  }

  fn deliver_late_old_result(&mut self, old_gen: u64) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    let old_epoch = self.gen_to_epoch.get(&old_gen).copied().unwrap_or(old_gen);
    let before = self.env.core.as_ref().map_or(0, |c| c.view().counters().stale_epoch_rejections);
    let report = ControlInput::Report(ReportControl::ReportComplete {
      repo: FakeOrcaSyncEnv::repo_id()?,
      task,
      epoch: old_epoch,
      closed_issues: Vec::new(),
    });
    let _ = self.env.drive(RuntimeInput::Control(report), None)?;
    let after = self.env.core.as_ref().map_or(before, |c| c.view().counters().stale_epoch_rejections);
    self.cumulative_late_old_rejected = self.cumulative_late_old_rejected.saturating_add(after.saturating_sub(before));
    Ok(())
  }

  fn record_pre_commit_restart_baseline(&mut self) -> Result<(), String> {
    let history = self.env.read_orca_history(&self.gen_to_marker)?;
    let current_reqs = history.requests.get(&self.active_gen).copied().unwrap_or(0);
    if let Some(prev) = self.requests_at_last_pre_commit_restart {
      self.cumulative_redelivery_before_commit =
        self.cumulative_redelivery_before_commit.saturating_add(current_reqs.saturating_sub(prev));
    }
    self.requests_at_last_pre_commit_restart = Some(current_reqs);
    Ok(())
  }

  fn active_unconfirmed_attempts(&self) -> Result<u64, String> {
    let Some(task) = &self.task else {
      return Ok(0);
    };
    let rows = self.env.read_sqlite_committed(task)?;
    let attempts = rows
      .iter()
      .rev()
      .find(|r| {
        !r.acknowledged_old_run
          && self.idempotency_key_to_gen(r.idempotency_key.as_deref()) == Some(self.active_gen)
          && matches!(r.outbox_status.as_deref(), Some("in_flight" | "failed_retry"))
      })
      .map_or(0, |r| r.attempts);
    Ok(attempts)
  }

  fn restart_before_db_commit(&mut self, ext_already_started: bool) -> Result<(), String> {
    self.pre_commit_restart_started = Some(ext_already_started);
    self.stop_requested = false;
    self.stop_during_worker_start = false;
    if let Some(round) = self.inflight.take() {
      self.inflight_at_task_list = false;
      self.env.set_flag("hidden", true)?;
      let cmd = if ext_already_started { "lose-started" } else { "lose" };
      let _ = self.env.finish_inflight_via_fifo(round, cmd)?;
    }
    self.env.set_flag("marked", ext_already_started)?;
    self.env.set_flag("hidden", !ext_already_started)?;
    if ext_already_started {
      self.env.set_old_worker_verdict("live")?;
      self.env.set_flag("old-run-unreconciled", false)?;
    } else {
      // 未起動であっても SQLite の OrcaStartUnconfirmed 行は改ざんせずそのまま保持し、
      // 再起動後の照合（ReconcileStart）で実ランタイムが再送を抑止することを観測する。
      self.env.set_flag("old-run-unreconciled", true)?;
    }
    self.record_pre_commit_restart_baseline()?;
    self.env.core = None;
    Ok(())
  }

  fn latest_active_outbox_attempts(&self) -> Result<(Option<String>, u64), String> {
    let Some(task) = &self.task else {
      return Ok((None, 0));
    };
    let rows = self.env.read_sqlite_committed(task)?;
    let row = rows.iter().rev().find(|r| !r.acknowledged_old_run);
    Ok(row.map_or((None, 0), |r| (r.idempotency_key.clone(), r.attempts)))
  }

  /// `record_start` 失敗（`LaunchedUnrecorded`＝dispatch 保存済み）からの再起動・ゲート再試行経路を検証する補助入口。
  pub fn verify_launched_unrecorded_gate_retry(&mut self) -> Result<(), String> {
    self.begin_task_list(1)?;
    self.request_start(1)?;
    self.resolve_external_start(1)?;
    let round = self.inflight.take().ok_or_else(|| "missing inflight round for FailGate".to_string())?;
    self.inflight_at_task_list = false;
    let _ = self.env.finish_inflight_via_record(round, RecordCmd::FailGate)?;
    let task = self.ensure_task_enqueued()?;
    let before_restart = self.env.read_sqlite_committed(&task)?;
    if !before_restart.iter().any(|r| !r.acknowledged_old_run && r.dispatch_id.is_some()) {
      return Err("LaunchedUnrecorded expected dispatch_id persisted before restart".to_string());
    }
    self.env.core = None;
    self.env.set_flag("gate-down", false)?;
    self.env.advance_clock(60);
    let _ = self.env.boot_and_restart()?;
    let after_restart = self.env.read_sqlite_committed(&task)?;
    let committed = after_restart
      .iter()
      .any(|r| !r.acknowledged_old_run && r.dispatch_id.is_some() && r.outbox_status.as_deref() == Some("delivered"));
    if !committed {
      return Err("LaunchedUnrecorded gate retry did not commit delivery after restart".to_string());
    }
    let history = self.env.read_orca_history(&self.gen_to_marker)?;
    if history.requests.get(&1).copied().unwrap_or(0) != 1 {
      return Err(format!("LaunchedUnrecorded retry sent duplicate worker-start: {:?}", history.requests));
    }
    Ok(())
  }

  fn restart_after_outcome_before_db_commit(&mut self) -> Result<(), String> {
    // 実ランタイムが成功応答（dispatchId）を受信して `record_start` 境界へ到達した後、
    // 結果を `RuntimeCore` へ渡して SQLite へ保存する前にラウンドを中断する。
    self.pre_commit_restart_started = Some(true);
    self.stop_requested = false;
    self.stop_during_worker_start = false;
    let round = self
      .inflight
      .take()
      .ok_or_else(|| "restart_after_outcome_before_db_commit without inflight round".to_string())?;
    self.inflight_at_task_list = false;
    let _ = self.env.finish_inflight_via_record(round, RecordCmd::AbortBeforeCore)?;
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    if rows.iter().any(|r| !r.acknowledged_old_run && r.dispatch_id.is_some()) {
      return Err("expected SQLite dispatch_id to remain NULL before DB commit on restart".to_string());
    }
    self.env.set_flag("marked", true)?;
    self.env.set_flag("hidden", false)?;
    self.env.set_old_worker_verdict("live")?;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.record_pre_commit_restart_baseline()?;
    self.env.core = None;
    Ok(())
  }

  fn reconcile_pending_commit(&mut self, marker_visible: bool) -> Result<(), String> {
    let already_started = self.pre_commit_restart_started.ok_or_else(|| "no pending restart".to_string())?;
    if marker_visible && !already_started {
      return Err(
        "reconcilePendingCommit(markerVisible=true) is invalid when external start never occurred".to_string(),
      );
    }
    let before_attempts = self.active_unconfirmed_attempts()?;
    self.env.reset_sim_clock()?;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("hidden", !marker_visible)?;
    self.env.set_flag("gate-down", true)?;
    if self.env.core.is_none() {
      self.env.advance_clock(60);
      let _ = self.env.boot_and_restart_until(None)?;
    } else {
      self.env.advance_clock(RetrySchedule::MAX_BACKOFF_SECS);
      let _ = self.env.drive(RuntimeInput::Timer(TimerInput::OutboxDue), None)?;
    }
    if !marker_visible {
      let after_attempts = self.active_unconfirmed_attempts()?;
      self.unconfirmed_attempt_delta_on_hold = after_attempts.saturating_sub(before_attempts);
    } else if self.active_gen == 1 {
      self.observe_old_run_via_adapter()?;
    }
    Ok(())
  }

  fn restart_after_db_commit(&mut self) -> Result<(), String> {
    self.stop_requested = false;
    self.stop_during_worker_start = false;
    self.env.advance_clock(60);
    let _ = self.env.boot_and_restart()?;
    self.reopen_db_after_stop()
  }

  fn has_pending_unconfirmed_delivery(&self) -> bool {
    let sql = self.observe_sqlite();
    sql.readable && sql.error.is_none() && sql.unconfirmed_key == Some(self.active_gen) && sql.unconfirmed_retryable
  }

  fn request_stop(&mut self) -> Result<(), String> {
    self.stop_requested = true;
    if let Some(round) = &self.inflight {
      round.request_stop();
      if !self.gen_to_epoch.is_empty() {
        self.stop_during_worker_start = true;
      }
      return Ok(());
    }
    if !self.gen_to_epoch.is_empty() && self.has_pending_unconfirmed_delivery() {
      // PhaseHeld（印不可視保留中・未照合旧 Run 保留中）の停止要求も、実 SyncDriver::drive_until の
      // task-list 同期点を開いて同一ラウンド内で stop_flag を立てる。
      let input = if self.env.core.is_none() {
        let core = StartupOutcome::boot(
          &self.env.config_path(),
          &FakeOrcaSyncEnv::env_snapshot(),
          FakeOrcaSyncEnv::healthy_budget()?,
        )
        .map_err(|e| format!("boot for held stop: {e:?}"))?;
        self.env.core = Some(core);
        RuntimeInput::Restarted
      } else {
        self.env.advance_clock(RetrySchedule::MAX_BACKOFF_SECS);
        RuntimeInput::Timer(TimerInput::OutboxDue)
      };
      self.env.set_flag("hidden", true)?;
      self.env.set_flag("gate-down", true)?;
      self.env.reset_sim_clock()?;
      let round = self.env.start_inflight_launch(self.active_gen, input, true, self.fault)?;
      round.request_stop();
      self.inflight = Some(round);
      self.inflight_at_task_list = true;
      self.stop_during_worker_start = true;
    }
    Ok(())
  }

  fn abort_before_worker_start(&mut self) -> Result<(), String> {
    if !self.stop_requested {
      return Err("abortBeforeWorkerStart refused: requestStop was not received during task-list".to_string());
    }
    self.env.set_flag("pause-worker-start", false)?;
    let round = self.inflight.take().ok_or_else(|| "abortBeforeWorkerStart without inflight task-list".to_string())?;
    self.inflight_at_task_list = false;
    let (before_key, before_attempts) = self.latest_active_outbox_attempts()?;
    let _ = self.env.finish_inflight_via_fifo(round, "proceed")?;
    let (after_key, after_attempts) = self.latest_active_outbox_attempts()?;
    if before_key != after_key {
      return Err(format!("pre-start stop changed delivery key: before={before_key:?}, after={after_key:?}"));
    }
    self.attempt_delta_on_pre_start_stop = after_attempts.saturating_sub(before_attempts);
    let elapsed = self.env.read_sim_clock()?;
    if elapsed == 0 {
      return Err("simulated clock did not advance during task-list".to_string());
    }
    Ok(())
  }

  fn finish_stop_after_commit(&mut self) -> Result<(), String> {
    // 既知の外部起動結果が未確定のまま停止に入った場合でも、実ランタイムは結果を落とさず永続化して停止する。
    if let Some(round) = self.inflight.take() {
      self.inflight_at_task_list = false;
      self.env.set_flag("gate-down", false)?;
      self.env.set_flag("hidden", false)?;
      let _ = self.env.finish_inflight_via_record(round, RecordCmd::Commit)?;
    }
    self.env.core = None;
    Ok(())
  }

  fn finish_stop_preserving_unconfirmed(&mut self) -> Result<(), String> {
    let round =
      self.inflight.take().ok_or_else(|| "finishStopPreservingUnconfirmed without inflight stop round".to_string())?;
    let at_task_list = self.inflight_at_task_list;
    self.inflight_at_task_list = false;
    self.env.set_flag("hidden", true)?;
    let cmd = if at_task_list { "proceed" } else { "lose" };
    let interrupted = self.env.finish_inflight_via_fifo(round, cmd)?;
    if !interrupted {
      return Err(
        "finishStopPreservingUnconfirmed expected same-round drive_until to observe stop interruption".into(),
      );
    }
    self.env.core = None;
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let preserved = rows.iter().rev().find(|r| {
      !r.acknowledged_old_run
        && self.idempotency_key_to_gen(r.idempotency_key.as_deref()) == Some(self.active_gen)
        && matches!(r.outbox_status.as_deref(), Some("in_flight" | "failed_retry"))
        && matches!(r.last_error_code.as_deref(), Some("OrcaStartUnconfirmed" | "Unavailable"))
        && r.dispatch_id.is_none()
    });
    if preserved.is_none() {
      return Err(format!("missing persisted unconfirmed row on stop for gen={}", self.active_gen));
    }
    self.unconfirmed_stop_preserved = true;
    Ok(())
  }

  fn restart_from_stopped_unconfirmed(&mut self, ext_already_started: bool) -> Result<(), String> {
    if ext_already_started {
      // 通常経路と同じ dispatch-seq 採番で一意の dispatch ID を発行し、starts と task-list 一覧へ冪等記録する。
      let marker = self
        .gen_to_marker
        .get(&self.active_gen)
        .cloned()
        .ok_or_else(|| format!("missing marker for active gen {}", self.active_gen))?;
      let _ = self.env.allocate_dispatch_id(&marker)?;
      let raw_key = self
        .gen_to_idempotency_key
        .get(&self.active_gen)
        .cloned()
        .ok_or_else(|| format!("missing idempotency key for active gen {}", self.active_gen))?;
      let key = IdempotencyKey::parse(&raw_key).map_err(|e| format!("idempotency key: {e:?}"))?;
      self.env.write_listing_marker(&key)?;
      let path = self.env.dir.path().join("starts");
      let mut text = std::fs::read_to_string(&path).map_err(|e| format!("read starts: {e}"))?;
      if !text.lines().any(|line| line.contains(&marker)) {
        text.push_str(&format!("{marker}\n"));
        std::fs::write(&path, text).map_err(|e| format!("write starts: {e}"))?;
      }
    }
    // persisted_unconfirmed_key（SQLite 上の OrcaStartUnconfirmed 行）は DB 確定時まで保持する。
    self.restart_before_db_commit(ext_already_started)
  }

  fn reopen_db_after_stop(&mut self) -> Result<(), String> {
    self.reopened_snapshot = None;
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let issued = self.env.read_issued_dispatches()?;
    let mut latest = None;
    for row in &rows {
      if !row.acknowledged_old_run && row.outbox_status.as_deref() == Some("delivered") {
        latest = Some(self.map_delivered_row(row, &issued)?);
      }
    }
    self.reopened_snapshot = latest;
    Ok(())
  }

  fn map_delivered_row(
    &self,
    row: &SqliteDispatchRow,
    issued: &BTreeMap<String, String>,
  ) -> Result<ReopenedTriple, String> {
    let generation = self
      .epoch_to_gen(row.epoch)
      .ok_or_else(|| format!("unmapped delivered epoch {} in worker_dispatches", row.epoch))?;
    let key_gen = self
      .idempotency_key_to_gen(row.idempotency_key.as_deref())
      .ok_or_else(|| format!("unmapped delivered idempotency_key {:?}", row.idempotency_key))?;
    let stored_dispatch =
      row.dispatch_id.as_deref().ok_or_else(|| format!("delivered epoch {} has NULL dispatch_id", row.epoch))?;
    let dispatch_gen = self.resolve_dispatch_id_to_gen(stored_dispatch, issued)?;
    Ok((generation, dispatch_gen, key_gen))
  }

  fn resolve_dispatch_id_to_gen(
    &self,
    stored_dispatch: &str,
    issued: &BTreeMap<String, String>,
  ) -> Result<u64, String> {
    for (generation, marker) in &self.gen_to_marker {
      if issued.get(marker).is_some_and(|did| did == stored_dispatch) {
        return Ok(*generation);
      }
    }
    Err(format!("SQLite dispatch_id `{stored_dispatch}` does not match any fake Orca issued dispatch {issued:?}"))
  }

  fn epoch_to_gen(&self, epoch: u64) -> Option<u64> {
    self.gen_to_epoch.iter().find_map(|(generation, ep)| (*ep == epoch).then_some(*generation))
  }

  fn idempotency_key_to_gen(&self, raw: Option<&str>) -> Option<u64> {
    let target = raw?;
    self.gen_to_idempotency_key.iter().find_map(|(generation, key)| (key == target).then_some(*generation))
  }

  fn observe(&self) -> ShellObservation {
    let history = self.env.read_orca_history(&self.gen_to_marker);
    let (fake_orca_readable, requests_by_gen, actual_starts_by_gen, unregistered_orca_requests) = match history {
      | Ok(h) => (true, h.requests, h.actual_starts, h.unregistered_requests),
      | Err(_) => (false, BTreeMap::new(), BTreeMap::new(), 0),
    };
    let sql = self.observe_sqlite();
    let (db_committed_gen, db_committed_dispatch, db_committed_key) = match sql.latest_commit {
      | Some((g, d, k)) => (Some(g), Some(d), Some(k)),
      | None => (None, None, None),
    };
    let (reopened_db_gen, reopened_db_dispatch, reopened_db_key) = match self.reopened_snapshot {
      | Some((g, d, k)) => (Some(g), Some(d), Some(k)),
      | None => (None, None, None),
    };
    let redelivery_before_commit_count =
      self.cumulative_redelivery_before_commit.saturating_add(match self.requests_at_last_pre_commit_restart {
        | Some(baseline) => requests_by_gen.get(&self.active_gen).copied().unwrap_or(0).saturating_sub(baseline),
        | None => 0,
      });
    let redelivery_after_commit_count = match self.total_requests_at_commit {
      | Some(baseline) => requests_by_gen.values().sum::<u64>().saturating_sub(baseline),
      | None => 0,
    };
    let observed_old_run_knowledge = if sql.operator_confirmed_not_started {
      ShellKnowledge::NotStarted
    } else if sql.stop_confirmed_exited {
      ShellKnowledge::Exited
    } else {
      self.observed_old_run_knowledge
    };
    let (stop_worker_calls_after_unknown, stop_show_checks) = self.observe_stop_unknown_calls();
    let stop_unknown_notice_count = if self.inflight.is_some() {
      sql.stop_unconfirmed_delivered_count
    } else {
      self.env.stop_unconfirmed_notice_count()
    };
    ShellObservation {
      observed_old_run_knowledge,
      stop_requested: self.stop_requested,
      unconfirmed_delivery_key: sql.unconfirmed_key,
      unconfirmed_retryable: sql.unconfirmed_retryable,
      unconfirmed_attempt_delta_on_hold: self.unconfirmed_attempt_delta_on_hold,
      attempt_delta_on_pre_start_stop: self.attempt_delta_on_pre_start_stop,
      requests_by_gen,
      actual_starts_by_gen,
      unregistered_orca_requests,
      db_committed_gen,
      db_committed_dispatch,
      db_committed_key,
      persisted_unconfirmed_key: sql.persisted_unconfirmed_key,
      committed_gens: sql.committed_gens,
      reopened_db_gen,
      reopened_db_dispatch,
      reopened_db_key,
      late_old_rejected_count: self.cumulative_late_old_rejected,
      redelivery_before_commit_count,
      redelivery_after_commit_count,
      sqlite_readable: sql.readable,
      sqlite_error: sql.error,
      fake_orca_readable,
      operator_confirmed_not_started: sql.operator_confirmed_not_started,
      stop_unknown_active: sql.stop_unknown_active,
      stop_unknown_notice_count,
      stop_unknown_notified: stop_unknown_notice_count == 1,
      stop_worker_calls_after_unknown,
      stop_show_checks,
      stop_confirmed_exited: sql.stop_confirmed_exited,
    }
  }

  fn observe_stop_unknown_calls(&self) -> (u64, u64) {
    let Some(start) = self.calls_len_at_stop_unknown else {
      return (0, 0);
    };
    let Ok(calls) = self.env.read_calls() else {
      return (0, 0);
    };
    let lines: Vec<&str> = calls.lines().collect();
    let after_unknown = lines.get(start..).unwrap_or(&[]);
    let stop_calls = u64::try_from(after_unknown.iter().filter(|&&line| line == "stop").count()).unwrap_or(u64::MAX);
    let show_end = self.calls_len_at_stop_exited.unwrap_or(lines.len()).min(lines.len());
    let show_slice = if start <= show_end { &lines[start..show_end] } else { &[] };
    let show_checks = u64::try_from(show_slice.iter().filter(|&&line| line == "show").count()).unwrap_or(u64::MAX);
    (stop_calls, show_checks)
  }

  fn observe_sqlite(&self) -> SqliteObservation {
    let empty = SqliteObservation {
      readable: true,
      error: None,
      committed_gens: Vec::new(),
      latest_commit: None,
      unconfirmed_key: None,
      unconfirmed_retryable: false,
      persisted_unconfirmed_key: None,
      operator_confirmed_not_started: false,
      stop_unknown_active: false,
      stop_confirmed_exited: false,
      stop_unconfirmed_delivered_count: 0,
    };
    let Some(task) = &self.task else {
      return empty;
    };
    let Ok(rows) = self.env.read_sqlite_committed(task) else {
      return SqliteObservation { readable: false, ..empty };
    };
    let Ok(flags) = self.env.read_sqlite_shell_flags(task) else {
      return SqliteObservation { readable: false, ..empty };
    };
    let Ok(issued) = self.env.read_issued_dispatches() else {
      return SqliteObservation { readable: false, ..empty };
    };
    let mut out = SqliteObservation {
      operator_confirmed_not_started: flags.operator_confirmed_not_started,
      stop_unknown_active: flags.stop_unknown_active,
      stop_confirmed_exited: flags.stop_confirmed_exited,
      stop_unconfirmed_delivered_count: flags.stop_unconfirmed_delivered_count,
      ..empty
    };
    for row in &rows {
      if row.acknowledged_old_run {
        continue;
      }
      if row.outbox_status.as_deref() == Some("delivered") {
        match self.map_delivered_row(row, &issued) {
          | Ok(triple) => {
            if out.committed_gens.contains(&triple.0) {
              return SqliteObservation {
                readable: true,
                error: Some(format!("duplicate committed worker_dispatches row for gen={}", triple.0)),
                ..out
              };
            }
            out.committed_gens.push(triple.0);
            out.latest_commit = Some(triple);
          },
          | Err(err) => return SqliteObservation { readable: true, error: Some(err), ..out },
        }
      } else if let Some(key_gen) = self.idempotency_key_to_gen(row.idempotency_key.as_deref()) {
        let retryable = matches!(row.outbox_status.as_deref(), Some("in_flight" | "failed_retry"));
        out.unconfirmed_key = Some(key_gen);
        out.unconfirmed_retryable = retryable;
        if self.unconfirmed_stop_preserved && retryable {
          out.persisted_unconfirmed_key = Some(key_gen);
        }
      }
    }
    out.committed_gens.sort_unstable();
    out
  }
}
