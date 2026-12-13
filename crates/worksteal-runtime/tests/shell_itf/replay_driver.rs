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
use crate::fake_orca_env::{ALPHA, FakeOrcaSyncEnv, InflightLaunchRound, SqliteDispatchRow};
use crate::fault_injection::ShellFaultMode;
use crate::itf_state::ItfState;
use crate::itf_trace::ItfTrace;
use crate::observation::{ShellObservation, compare_expected_observed};

type ReopenedTriple = (u64, u64, u64);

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
  /// 同一 `SyncDriver::drive_until` ラウンドで一時停止中の `worker-start` ハンドル。
  inflight: Option<InflightLaunchRound>,
  /// `inflight` ラウンド開始時点の `calls` 行数（同ラウンドの呼び出し列検証用）。
  calls_len_at_inflight_start: usize,
  /// `worker-start` 開始後に停止要求を受けたか。
  stop_during_worker_start: bool,
  /// DB 確定前再起動時の外部実起動有無。
  pre_commit_restart_started: Option<bool>,
  /// DB 確定前再起動時点の偽 Orca 要求数。
  requests_at_pre_commit_restart: Option<u64>,
  /// DB 確定時点の偽 Orca 総要求数。
  total_requests_at_commit: Option<u64>,
  /// 停止／再起動後に SQLite を再オープンして読み出した `(gen, dispatch_gen, key_gen)`。
  reopened_snapshot: Option<ReopenedTriple>,
  /// 成否不明のまま停止した際に SQLite へ永続保持された未確定配送キー。
  persisted_unconfirmed_key: Option<u64>,
  /// 再起動をまたいで累計する旧世代拒否件数（実 `stale_epoch_rejections` の差分累計）。
  cumulative_late_old_rejected: u64,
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
      calls_len_at_inflight_start: 0,
      stop_during_worker_start: false,
      pre_commit_restart_started: None,
      requests_at_pre_commit_restart: None,
      total_requests_at_commit: None,
      reopened_snapshot: None,
      persisted_unconfirmed_key: None,
      cumulative_late_old_rejected: 0,
    })
  }

  /// `mbt::actionTaken` / `mbt::nondetPicks` を持つ ITF トレース（ミュータント反例 ITF 等）を再生する。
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
    match action {
      | ShellAction::SeedUnknownOldLaunch(_)
      | ShellAction::HoldUnknownStart
      | ShellAction::ReconcileOldRun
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
      | ShellAction::ReconcilePendingCommit => self.reconcile_pending_commit(),
      | ShellAction::RestartAfterDbCommit => self.restart_after_db_commit(),
      | ShellAction::RequestStop => {
        self.request_stop();
        Ok(())
      },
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

  fn seed_unknown_old_launch(&mut self, fact: ExternalFact) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.active_gen = 1;
    self.observed_old_run_knowledge = ShellKnowledge::Unknown;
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
    // 旧 Run 照合（reconcileOldRun）を実行するまでは旧 Run の状態が未確定であることを偽 Orca 側へ設定する。
    self.env.set_flag("old-run-unreconciled", true)?;
    Ok(())
  }

  fn hold_unknown_start(&mut self) -> Result<(), String> {
    self.env.advance_clock(60);
    let _ = self.env.boot_and_restart()?;
    Ok(())
  }

  fn reconcile_old_run(&mut self) -> Result<(), String> {
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("hidden", false)?;
    self.env.advance_clock(60);
    let raw_key = self.gen_to_idempotency_key.get(&1).cloned().ok_or_else(|| "missing gen=1 key".to_string())?;
    let key = IdempotencyKey::parse(&raw_key).map_err(|e| format!("idempotency key: {e:?}"))?;
    // 実 `OrcaCliAdapter::reconcile_worker` および `OrcaPort` を通じて旧 Run の照合結果を観測する。
    self.observed_old_run_knowledge = self.env.reconcile_old_run_via_adapter(&key)?;
    Ok(())
  }

  fn allow_reassign(&mut self) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    // ドライバ側のフラグ自己判定は行わず、実 `SqliteStore::acknowledge_orca_run` と
    // `OrcaCliAdapter::reconcile_worker` 自身の照合・拒否判定を通す。
    let acknowledged = self.env.acknowledge_old_run_via_store("run_clock_2")?;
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
    let recover = ControlInput::Task(TaskControl::RecoverEscalated { repo: FakeOrcaSyncEnv::repo_id()?, task });
    let _ = self.env.drive(RuntimeInput::Control(recover), None)?;
    self.env.advance_clock(3600);
    let _ = self.env.drive(RuntimeInput::Timer(TimerInput::CooldownSweep), None)?;
    self.register_clean_worktree_inspections();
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
    let _task = self.ensure_task_enqueued()?;
    self.active_gen = generation;
    self.env.reset_sim_clock()?;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("fail-start", false)?;
    self.env.set_flag("lose", false)?;
    self.env.set_flag("hidden", false)?;
    self.env.set_flag("defer-outcome", false)?;
    self.env.set_flag("gate-down", false)?;
    self.stop_during_worker_start = false;
    Ok(())
  }

  fn request_start(&mut self, generation: u64) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.active_gen = generation;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("gate-down", false)?;
    self.env.set_flag("hidden", true)?;
    let round = if self.pre_commit_restart_started == Some(false) {
      self.env.advance_clock(RetrySchedule::MAX_BACKOFF_SECS);
      self.env.core = None;
      let core = StartupOutcome::boot(
        &self.env.config_path(),
        &FakeOrcaSyncEnv::env_snapshot(),
        FakeOrcaSyncEnv::healthy_budget()?,
      )
      .map_err(|e| format!("boot for redelivery: {e:?}"))?;
      self.env.core = Some(core);
      self.env.reset_sim_clock()?;
      self.calls_len_at_inflight_start = self.env.read_calls()?.lines().count();
      self.env.start_inflight_launch(RuntimeInput::Restarted)?
    } else {
      if generation == 2 {
        let _ = self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), None)?;
      }
      self.env.reset_sim_clock()?;
      self.calls_len_at_inflight_start = self.env.read_calls()?.lines().count();
      self.env.start_inflight_launch(RuntimeInput::Timer(TimerInput::ScheduleRound))?
    };
    self.inflight = Some(round);
    let rows = self.env.read_sqlite_committed(&task)?;
    let latest = rows.last().ok_or_else(|| "request_start missing dispatch row".to_string())?;
    let key = self.register_gen_marker(generation, &task, latest.epoch)?;
    self.env.write_listing_marker(&key)?;
    Ok(())
  }

  fn resolve_external_start(&mut self, _generation: u64) -> Result<(), String> {
    let round = self.inflight.as_mut().ok_or_else(|| "resolve_external_start without inflight launch".to_string())?;
    round.send_cmd("resolve")?;
    round.wait_for("resolved")
  }

  fn commit_delivery_to_db(&mut self, generation: u64) -> Result<(), String> {
    self.env.set_flag("gate-down", false)?;
    self.env.set_flag("hidden", false)?;
    if let Some(round) = self.inflight.take() {
      let interrupted = self.env.finish_inflight_launch(round, "commit")?;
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
    self.persisted_unconfirmed_key = None;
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

  fn restart_before_db_commit(&mut self, ext_already_started: bool) -> Result<(), String> {
    self.pre_commit_restart_started = Some(ext_already_started);
    self.stop_during_worker_start = false;
    if let Some(round) = self.inflight.take() {
      self.env.set_flag("hidden", true)?;
      let cmd = if ext_already_started { "lose-started" } else { "lose" };
      let _ = self.env.finish_inflight_launch(round, cmd)?;
    }
    self.env.set_flag("marked", ext_already_started)?;
    self.env.set_flag("hidden", !ext_already_started)?;
    if ext_already_started {
      // 外部で起動済みの旧ワーカーは生存中（reconcile_worker が未終了として拒否する実状態）。
      self.env.set_old_worker_verdict("live")?;
      self.env.set_flag("old-run-unreconciled", false)?;
    } else {
      let idempotency_key = self
        .gen_to_idempotency_key
        .get(&self.active_gen)
        .cloned()
        .ok_or_else(|| format!("missing idempotency key for active gen {}", self.active_gen))?;
      self.env.simulate_in_flight_crash(&idempotency_key)?;
      std::fs::write(self.env.dir.path().join("starts"), "").map_err(|e| format!("clear starts: {e}"))?;
      self.env.set_flag("old-run-unreconciled", true)?;
    }
    let history = self.env.read_orca_history(&self.gen_to_marker)?;
    let current_reqs = history.requests.get(&self.active_gen).copied().unwrap_or(0);
    self.requests_at_pre_commit_restart = Some(current_reqs);
    self.env.core = None;
    Ok(())
  }

  fn restart_after_outcome_before_db_commit(&mut self) -> Result<(), String> {
    // 外部実起動は既に resolveExternalStart で計上済み（starts に記録済み）なので二重加算せず再起動する。
    self.pre_commit_restart_started = Some(true);
    if let Some(round) = self.inflight.take() {
      self.env.set_flag("hidden", true)?;
      let _ = self.env.finish_inflight_launch(round, "lose")?;
    }
    self.env.set_flag("marked", true)?;
    self.env.set_flag("hidden", false)?;
    self.env.set_old_worker_verdict("live")?;
    self.env.set_flag("old-run-unreconciled", false)?;
    let history = self.env.read_orca_history(&self.gen_to_marker)?;
    let current_reqs = history.requests.get(&self.active_gen).copied().unwrap_or(0);
    self.requests_at_pre_commit_restart = Some(current_reqs);
    self.env.core = None;
    Ok(())
  }

  fn reconcile_pending_commit(&mut self) -> Result<(), String> {
    let already_started = self.pre_commit_restart_started.ok_or_else(|| "no pending restart".to_string())?;
    self.env.reset_sim_clock()?;
    self.env.set_flag("old-run-unreconciled", false)?;
    self.env.set_flag("hidden", !already_started)?;
    self.env.set_flag("gate-down", true)?;
    self.env.advance_clock(60);
    let stop_at = (!already_started).then_some(1_u64);
    let _ = self.env.boot_and_restart_until(stop_at)?;
    Ok(())
  }

  fn restart_after_db_commit(&mut self) -> Result<(), String> {
    self.env.advance_clock(60);
    let _ = self.env.boot_and_restart()?;
    self.reopen_db_after_stop()
  }

  fn request_stop(&mut self) {
    if let Some(round) = &self.inflight {
      round.request_stop();
      self.stop_during_worker_start = true;
    }
  }

  fn abort_before_worker_start(&mut self) -> Result<(), String> {
    let _task = self.ensure_task_enqueued()?;
    self.env.reset_sim_clock()?;
    let stop_at = if self.fault == ShellFaultMode::SkipStopRecheckAfterTaskList { 147 } else { 1 };
    let _ = self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), Some(stop_at))?;
    let elapsed = self.env.read_sim_clock()?;
    if elapsed == 0 {
      return Err("simulated clock did not advance during task-list".to_string());
    }
    Ok(())
  }

  fn finish_stop_after_commit(&mut self) -> Result<(), String> {
    // 既知の外部起動結果が未確定のまま停止に入った場合でも、実ランタイムは結果を落とさず永続化して停止する。
    if let Some(round) = self.inflight.take() {
      self.env.set_flag("gate-down", false)?;
      self.env.set_flag("hidden", false)?;
      let _ = self.env.finish_inflight_launch(round, "commit")?;
    }
    self.env.core = None;
    Ok(())
  }

  fn finish_stop_preserving_unconfirmed(&mut self) -> Result<(), String> {
    if let Some(round) = self.inflight.take() {
      self.env.set_flag("hidden", true)?;
      let interrupted = self.env.finish_inflight_launch(round, "lose")?;
      if !interrupted {
        return Err("Scenario 5b expected same-round drive_until to observe stop interruption".to_string());
      }
    }
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let preserved = rows.iter().rev().find(|r| {
      r.outbox_status.as_deref() == Some("failed_retry") && r.last_error_code.as_deref() == Some("OrcaStartUnconfirmed")
    });
    let row = preserved.ok_or_else(|| "missing persisted OrcaStartUnconfirmed row on stop".to_string())?;
    let key_gen = self
      .idempotency_key_to_gen(row.idempotency_key.as_deref())
      .ok_or_else(|| "unmapped persisted unconfirmed idempotency_key".to_string())?;
    self.persisted_unconfirmed_key = Some(key_gen);
    self.env.core = None;
    Ok(())
  }

  fn restart_from_stopped_unconfirmed(&mut self, ext_already_started: bool) -> Result<(), String> {
    self.persisted_unconfirmed_key = None;
    if ext_already_started {
      // 成否不明停止時に外部で既に起動完了していたケース：偽 Orca 側の外部結果・listing を整備して再起動する。
      let marker = self
        .gen_to_marker
        .get(&self.active_gen)
        .cloned()
        .ok_or_else(|| format!("missing marker for active gen {}", self.active_gen))?;
      let path = self.env.dir.path().join("starts");
      let mut text = std::fs::read_to_string(&path).map_err(|e| format!("read starts: {e}"))?;
      if !text.lines().any(|line| line.contains(&marker)) {
        text.push_str(&format!("{marker}\n"));
        std::fs::write(&path, text).map_err(|e| format!("write starts: {e}"))?;
      }
      let issued_path = self.env.dir.path().join("issued-dispatches");
      let mut issued = std::fs::read_to_string(&issued_path).map_err(|e| format!("read issued-dispatches: {e}"))?;
      if !issued.lines().any(|line| line.contains(&marker)) {
        issued.push_str(&format!("ctx_clock_1\t{marker}\n"));
        std::fs::write(&issued_path, issued).map_err(|e| format!("write issued-dispatches: {e}"))?;
      }
    }
    self.restart_before_db_commit(ext_already_started)
  }

  fn reopen_db_after_stop(&mut self) -> Result<(), String> {
    // 毎回リセットし、今回の再オープンで厳格に検証できた確定行だけを反映する。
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
    let (sqlite_readable, sqlite_error, committed_gens, latest_commit) = self.observe_sqlite();
    let (db_committed_gen, db_committed_dispatch, db_committed_key) = match latest_commit {
      | Some((g, d, k)) => (Some(g), Some(d), Some(k)),
      | None => (None, None, None),
    };
    let (reopened_db_gen, reopened_db_dispatch, reopened_db_key) = match self.reopened_snapshot {
      | Some((g, d, k)) => (Some(g), Some(d), Some(k)),
      | None => (None, None, None),
    };
    let redelivery_before_commit_count = match self.requests_at_pre_commit_restart {
      | Some(baseline) => requests_by_gen.get(&self.active_gen).copied().unwrap_or(0).saturating_sub(baseline),
      | None => 0,
    };
    let redelivery_after_commit_count = match self.total_requests_at_commit {
      | Some(baseline) => requests_by_gen.values().sum::<u64>().saturating_sub(baseline),
      | None => 0,
    };
    ShellObservation {
      observed_old_run_knowledge: self.observed_old_run_knowledge,
      requests_by_gen,
      actual_starts_by_gen,
      unregistered_orca_requests,
      db_committed_gen,
      db_committed_dispatch,
      db_committed_key,
      persisted_unconfirmed_key: self.persisted_unconfirmed_key,
      committed_gens,
      reopened_db_gen,
      reopened_db_dispatch,
      reopened_db_key,
      late_old_rejected_count: self.cumulative_late_old_rejected,
      redelivery_before_commit_count,
      redelivery_after_commit_count,
      sqlite_readable,
      sqlite_error,
      fake_orca_readable,
    }
  }

  fn observe_sqlite(&self) -> (bool, Option<String>, Vec<u64>, Option<ReopenedTriple>) {
    let Some(task) = &self.task else {
      return (true, None, Vec::new(), None);
    };
    let Ok(rows) = self.env.read_sqlite_committed(task) else {
      return (false, None, Vec::new(), None);
    };
    let Ok(issued) = self.env.read_issued_dispatches() else {
      return (false, None, Vec::new(), None);
    };
    let mut committed = Vec::new();
    let mut latest = None;
    for row in &rows {
      if !row.acknowledged_old_run && row.outbox_status.as_deref() == Some("delivered") {
        match self.map_delivered_row(row, &issued) {
          | Ok(triple) => {
            committed.push(triple.0);
            latest = Some(triple);
          },
          | Err(err) => return (true, Some(err), Vec::new(), None),
        }
      }
    }
    committed.sort_unstable();
    committed.dedup();
    (true, None, committed, latest)
  }
}
