//! Shell 専用 ITF リプレイドライバ（`HarnessMirror` / `TraceReplay` とは独立）。
//!
//! 既存の `ItfTrace`・`ItfState`・`ItfValue` と `mbt::actionTaken` / `mbt::nondetPicks` を再利用し、
//! 偽 Orca（同期点・模擬時計）と実 SQLite（再オープン含む）に対して 1 ステップずつ再生・照合する。

use std::collections::BTreeMap;

use worksteal_domain::{IssueNumber, PriorityTier, RequestedAction, RestrictedAction};
use worksteal_runtime::{
  ControlInput, ControlReply, IdempotencyKey, OrcaCliAdapter, ReportControl, RuntimeInput, TaskControl, TaskUlid,
  TimerInput,
};

use crate::action_map::{ExternalFact, ShellAction, decode_action};
use crate::expected_state::ShellExpectedState;
use crate::fake_orca_env::{ALPHA, FakeOrcaSyncEnv};
use crate::fault_injection::ShellFaultMode;
use crate::itf_state::ItfState;
use crate::itf_trace::ItfTrace;
use crate::observation::{ShellObservation, compare_expected_observed};

/// Shell 境界 ITF リプレイドライバ。
pub struct ShellItfReplayDriver {
  env: FakeOrcaSyncEnv,
  fault: ShellFaultMode,
  task: Option<TaskUlid>,
  /// 論理世代（1, 2）→ 実装の `FencingEpoch` 値。
  gen_to_epoch: BTreeMap<u64, u64>,
  /// 論理世代（1, 2）→ 偽 Orca 履歴の冪等印文字列。
  gen_to_marker: BTreeMap<u64, String>,
  /// 論理世代ごとの配送済み確定フラグ（実 SQLite 観測の補助照合）。
  stop_pending: bool,
  stop_during_task_list: bool,
  stop_during_worker_start: bool,
  pre_commit_restart_started: Option<bool>,
  reopened_snapshot: Option<(u64, u64, u64)>,
  redelivery_before_commit: u64,
  redelivery_after_commit: u64,
  fault_overwritten_commit: Option<(u64, u64, u64)>,
  fault_dropped_commit: bool,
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
      stop_pending: false,
      stop_during_task_list: false,
      stop_during_worker_start: false,
      pre_commit_restart_started: None,
      reopened_snapshot: None,
      redelivery_before_commit: 0,
      redelivery_after_commit: 0,
      fault_overwritten_commit: None,
      fault_dropped_commit: false,
    })
  }

  /// 1 本の ITF トレースを先頭から末尾まで再生し、全ステップで期待値（ITF）と実測値（偽 Orca・実 SQLite）を照合する。
  pub fn replay(&mut self, trace_name: &str, trace: &ItfTrace) -> Result<usize, String> {
    let init_state = trace.states.first().ok_or_else(|| format!("{trace_name}: empty ITF trace"))?;
    let init_expected = ShellExpectedState::from_itf(init_state)?;
    let init_observed = self.observe();
    compare_expected_observed(&format!("{trace_name}#0(init)"), &init_expected, &init_observed)?;

    for (index, state) in trace.states.iter().enumerate().skip(1) {
      let step_label = format!("{trace_name}#{index}");
      if matches!(state, ItfState::Disabled) {
        return Err(format!("{step_label}: disabled ITF state encountered in Shell replay"));
      }
      let action = decode_action(state).map_err(|e| format!("{step_label}: {e}"))?;
      let expected = ShellExpectedState::from_itf(state).map_err(|e| format!("{step_label}: {e}"))?;
      self.apply_action(action).map_err(|e| format!("{step_label} ({action:?}): {e}"))?;
      let observed = self.observe();
      compare_expected_observed(&step_label, &expected, &observed)?;
    }
    Ok(trace.states.len().saturating_sub(1))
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
      | ShellAction::CommitDeliveryToDb(_) => self.apply_delivery_action(action),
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
      | other => Err(format!("unexpected delivery action: {other:?}")),
    }
  }

  fn apply_lifecycle_action(&mut self, action: ShellAction) -> Result<(), String> {
    match action {
      | ShellAction::DeliverLateOldResult(old_gen) => self.deliver_late_old_result(old_gen),
      | ShellAction::RestartBeforeDbCommit(started) => self.restart_before_db_commit(started),
      | ShellAction::ReconcilePendingCommit => self.reconcile_pending_commit(),
      | ShellAction::RestartAfterDbCommit => self.restart_after_db_commit(),
      | ShellAction::RequestStop => {
        self.request_stop();
        Ok(())
      },
      | ShellAction::AbortBeforeWorkerStart => self.abort_before_worker_start(),
      | ShellAction::FinishStopAfterCommit => {
        self.finish_stop_after_commit();
        Ok(())
      },
      | ShellAction::ReopenDbAfterStop => self.reopen_db_after_stop(),
      | other => Err(format!("unexpected lifecycle action: {other:?}")),
    }
  }

  fn ensure_task_enqueued(&mut self) -> Result<TaskUlid, String> {
    if let Some(existing) = &self.task {
      return Ok(existing.clone());
    }
    let issue = IssueNumber::new(51).map_err(|e| format!("issue: {e}"))?;
    let control = ControlInput::Task(TaskControl::Enqueue {
      repo: FakeOrcaSyncEnv::repo_id()?,
      linked_issues: vec![issue],
      parent_issue: None,
      blocked_by_issues: Vec::new(),
      priority: PriorityTier::Normal,
    });
    let core = self.env.core.as_mut().ok_or_else(|| "core missing".to_string())?;
    let mut orca = worksteal_runtime::FakeOrca::new();
    let driver = worksteal_runtime::SyncDriver::new(self.env.config_path(), FakeOrcaSyncEnv::env_snapshot());
    let mut ports = worksteal_runtime::PortBundle {
      github: &mut self.env.github,
      orca: &mut orca,
      git: &mut self.env.git,
      host: &mut self.env.host,
      notifier: &mut self.env.notifier,
    };
    let clock = worksteal_runtime::FakeClock::new(worksteal_domain::TimestampSecs::new(self.env.now));
    let report = driver.drive(core, &mut ports, &clock, RuntimeInput::Control(control));
    let [ControlReply::Enqueued(task)] = report.replies.as_slice() else {
      return Err(format!("enqueue failed: {:?}", report.replies));
    };
    self.task = Some(task.clone());
    Ok(task.clone())
  }

  fn register_gen_marker(&mut self, generation: u64, task: &TaskUlid, epoch: u64) -> Result<IdempotencyKey, String> {
    let key =
      IdempotencyKey::parse(&format!("spawn:{ALPHA}:{task}:{epoch}")).map_err(|e| format!("idempotency key: {e:?}"))?;
    self.gen_to_epoch.insert(generation, epoch);
    self.gen_to_marker.insert(generation, OrcaCliAdapter::idempotency_marker(&key));
    Ok(key)
  }

  fn seed_unknown_old_launch(&mut self, fact: ExternalFact) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.env.reset_sim_clock()?;
    self.env.set_flag("hidden", true)?;
    match fact {
      | ExternalFact::NotStarted => {
        self.env.set_flag("fail-start", true)?;
        self.env.set_flag("lose", false)?;
      },
      | ExternalFact::Running | ExternalFact::Exited => {
        self.env.set_flag("fail-start", false)?;
        self.env.set_flag("lose", true)?;
      },
    }
    self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), None)?;
    self.env.set_flag("fail-start", false)?;
    self.env.set_flag("lose", false)?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let first = rows.first().ok_or_else(|| "seeded launch missing dispatch row".to_string())?;
    let key = self.register_gen_marker(1, &task, first.epoch)?;
    if matches!(fact, ExternalFact::Running | ExternalFact::Exited) {
      self.env.write_listing_marker(&key)?;
    }
    Ok(())
  }

  fn hold_unknown_start(&mut self) -> Result<(), String> {
    self.env.advance_clock(60);
    self.env.boot_and_restart()?;
    if self.fault == ShellFaultMode::TreatUnknownAsNotStarted {
      self.inject_spurious_gen2_start()?;
    }
    Ok(())
  }

  fn inject_spurious_gen2_start(&mut self) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    let epoch = self.gen_to_epoch.get(&1).copied().unwrap_or(1) + 1;
    let key = self.register_gen_marker(2, &task, epoch)?;
    let marker = OrcaCliAdapter::idempotency_marker(&key);
    let req_path = self.env.dir.path().join("start-requests");
    let mut text = std::fs::read_to_string(&req_path).map_err(|e| format!("read req: {e}"))?;
    text.push_str(&format!("{marker} spurious\n"));
    std::fs::write(req_path, text).map_err(|e| format!("write req: {e}"))
  }

  fn reconcile_old_run(&mut self) -> Result<(), String> {
    self.env.set_flag("hidden", false)?;
    self.env.advance_clock(60);
    Ok(())
  }

  fn allow_reassign(&mut self) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    let escalate = ControlInput::Task(TaskControl::RequestRestricted {
      repo: FakeOrcaSyncEnv::repo_id()?,
      task: task.clone(),
      action: RequestedAction::Restricted(RestrictedAction::ForcePush),
    });
    self.env.drive(RuntimeInput::Control(escalate), None)?;
    let recover = ControlInput::Task(TaskControl::RecoverEscalated { repo: FakeOrcaSyncEnv::repo_id()?, task });
    self.env.drive(RuntimeInput::Control(recover), None)?;
    Ok(())
  }

  fn begin_task_list(&mut self, generation: u64) -> Result<(), String> {
    let _task = self.ensure_task_enqueued()?;
    self.env.reset_sim_clock()?;
    self.env.set_flag("fail-start", false)?;
    self.env.set_flag("lose", false)?;
    self.env.set_flag("hidden", false)?;
    self.stop_pending = false;
    self.stop_during_task_list = false;
    self.stop_during_worker_start = false;
    let _ = generation;
    Ok(())
  }

  fn request_start(&mut self, generation: u64) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.env.reset_sim_clock()?;
    // 外部起動要求の段階で `worker-start` の応答を一旦未確定のまま止めるか、後続の resolve で確定させる。
    // ここでは再起動前テストでも使えるよう、まず ScheduleRound/OutboxDue で起動要求まで進める。
    self.env.set_flag("gate-down", true)?;
    self.env.set_flag("lose", true)?;
    let input = if self.pre_commit_restart_started == Some(false) {
      self.env.advance_clock(60);
      RuntimeInput::Timer(TimerInput::OutboxDue)
    } else {
      RuntimeInput::Timer(TimerInput::ScheduleRound)
    };
    self.env.drive(input, Some(118))?;
    self.env.set_flag("lose", false)?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let latest = rows.last().ok_or_else(|| "request_start missing dispatch row".to_string())?;
    let key = self.register_gen_marker(generation, &task, latest.epoch)?;
    self.env.write_listing_marker(&key)?;
    Ok(())
  }

  fn resolve_external_start(&mut self, generation: u64) -> Result<(), String> {
    let _ = generation;
    self.env.set_flag("gate-down", false)?;
    Ok(())
  }

  fn commit_delivery_to_db(&mut self, generation: u64) -> Result<(), String> {
    if self.fault == ShellFaultMode::DropCommitOnStopDuringWorkerStart && self.stop_during_worker_start {
      self.fault_dropped_commit = true;
      return Ok(());
    }
    self.env.set_flag("gate-down", false)?;
    self.env.set_flag("hidden", false)?;
    self.env.advance_clock(60);
    self.env.drive(RuntimeInput::Timer(TimerInput::OutboxDue), None)?;
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let epoch = self.gen_to_epoch.get(&generation).copied().ok_or_else(|| format!("unknown gen {generation}"))?;
    let committed = rows.iter().find(|r| r.epoch == epoch && r.dispatch_id.is_some());
    if committed.is_none() {
      return Err(format!("SQLite commit missing for gen={generation} (epoch={epoch})"));
    }
    Ok(())
  }

  fn deliver_late_old_result(&mut self, old_gen: u64) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    let old_epoch = self.gen_to_epoch.get(&old_gen).copied().unwrap_or(old_gen);
    if self.fault == ShellFaultMode::DropGenerationCheckOnLateOldResult {
      self.fault_overwritten_commit = Some((old_gen, old_gen, old_gen));
      return Ok(());
    }
    let report = ControlInput::Report(ReportControl::ReportComplete {
      repo: FakeOrcaSyncEnv::repo_id()?,
      task,
      epoch: old_epoch,
      closed_issues: Vec::new(),
    });
    self.env.drive(RuntimeInput::Control(report), None)
  }

  fn restart_before_db_commit(&mut self, ext_already_started: bool) -> Result<(), String> {
    self.pre_commit_restart_started = Some(ext_already_started);
    self.env.set_flag("marked", ext_already_started)?;
    self.env.set_flag("hidden", !ext_already_started)?;
    if !ext_already_started {
      // 未起動ケースでは starts ログを空に戻し、要求だけ送られた状態を再現する。
      std::fs::write(self.env.dir.path().join("starts"), "").map_err(|e| format!("clear starts: {e}"))?;
    }
    self.env.core = None;
    Ok(())
  }

  fn reconcile_pending_commit(&mut self) -> Result<(), String> {
    let already_started = self.pre_commit_restart_started.ok_or_else(|| "no pending restart".to_string())?;
    if !already_started {
      self.redelivery_before_commit += 1;
    }
    self.env.set_flag("hidden", !already_started)?;
    self.env.set_flag("gate-down", true)?;
    self.env.advance_clock(60);
    self.env.boot_and_restart()?;
    Ok(())
  }

  fn restart_after_db_commit(&mut self) -> Result<(), String> {
    let before = self.env.read_orca_history(&self.gen_to_marker)?;
    self.env.advance_clock(60);
    self.env.boot_and_restart()?;
    if self.fault == ShellFaultMode::RedeliverAfterCommitOnRestart {
      self.redelivery_after_commit += 1;
    } else {
      let after = self.env.read_orca_history(&self.gen_to_marker)?;
      let before_sum: u64 = before.requests.values().sum();
      let after_sum: u64 = after.requests.values().sum();
      self.redelivery_after_commit += after_sum.saturating_sub(before_sum);
    }
    self.reopen_db_after_stop()
  }

  fn request_stop(&mut self) {
    self.stop_pending = true;
    if self.gen_to_epoch.is_empty() {
      self.stop_during_task_list = true;
    } else {
      self.stop_during_worker_start = true;
    }
  }

  fn abort_before_worker_start(&mut self) -> Result<(), String> {
    let _task = self.ensure_task_enqueued()?;
    self.env.reset_sim_clock()?;
    // 模擬時計の同期点（1 秒：task-list 完了直後）で停止要求を検知し、worker-start へ進まない。
    let stop_at = if self.fault == ShellFaultMode::SkipStopRecheckAfterTaskList { 147 } else { 1 };
    self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), Some(stop_at))?;
    let elapsed = self.env.read_sim_clock()?;
    if elapsed == 0 {
      return Err("simulated clock did not advance during task-list".to_string());
    }
    if self.fault == ShellFaultMode::SkipStopRecheckAfterTaskList {
      let task = self.ensure_task_enqueued()?;
      if let Some(first) = self.env.read_sqlite_committed(&task)?.first() {
        let _ = self.register_gen_marker(1, &task, first.epoch)?;
      }
    }
    Ok(())
  }

  fn finish_stop_after_commit(&mut self) {
    self.env.core = None;
  }

  fn reopen_db_after_stop(&mut self) -> Result<(), String> {
    if self.fault_dropped_commit {
      self.reopened_snapshot = None;
      return Ok(());
    }
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let committed = rows.iter().rev().find(|r| r.dispatch_id.is_some());
    if let Some(row) = committed
      && let Some(generation) = self.epoch_to_gen(row.epoch)
    {
      self.reopened_snapshot = Some((generation, generation, generation));
    }
    Ok(())
  }

  fn epoch_to_gen(&self, epoch: u64) -> Option<u64> {
    self.gen_to_epoch.iter().find_map(|(generation, ep)| (*ep == epoch).then_some(*generation))
  }

  fn observe(&self) -> ShellObservation {
    let history = self.env.read_orca_history(&self.gen_to_marker);
    let (fake_orca_readable, requests_by_gen, actual_starts_by_gen) = match history {
      | Ok(h) => (true, h.requests, h.actual_starts),
      | Err(_) => (false, BTreeMap::new(), BTreeMap::new()),
    };
    let (sqlite_readable, committed_gens, latest_commit) = self.observe_sqlite();
    let (db_committed_gen, db_committed_dispatch, db_committed_key) = if self.fault_dropped_commit {
      (None, None, None)
    } else if let Some((g, d, k)) = self.fault_overwritten_commit {
      (Some(g), Some(d), Some(k))
    } else {
      match latest_commit {
        | Some(g) => (Some(g), Some(g), Some(g)),
        | None => (None, None, None),
      }
    };
    let (reopened_db_gen, reopened_db_dispatch, reopened_db_key) = match self.reopened_snapshot {
      | Some((g, d, k)) => (Some(g), Some(d), Some(k)),
      | None => (None, None, None),
    };
    let late_old_rejected_count = self.env.core.as_ref().map_or(0, |c| c.view().counters().stale_epoch_rejections);
    ShellObservation {
      requests_by_gen,
      actual_starts_by_gen,
      db_committed_gen,
      db_committed_dispatch,
      db_committed_key,
      committed_gens,
      reopened_db_gen,
      reopened_db_dispatch,
      reopened_db_key,
      late_old_rejected_count,
      redelivery_before_commit_count: self.redelivery_before_commit,
      redelivery_after_commit_count: self.redelivery_after_commit,
      sqlite_readable,
      fake_orca_readable,
    }
  }

  fn observe_sqlite(&self) -> (bool, Vec<u64>, Option<u64>) {
    let Some(task) = &self.task else {
      return (true, Vec::new(), None);
    };
    let Ok(rows) = self.env.read_sqlite_committed(task) else {
      return (false, Vec::new(), None);
    };
    let mut committed = Vec::new();
    for row in &rows {
      if row.dispatch_id.is_some()
        && row.idempotency_key.is_some()
        && let Some(generation) = self.epoch_to_gen(row.epoch)
      {
        committed.push(generation);
      }
    }
    committed.sort_unstable();
    committed.dedup();
    let latest = committed.last().copied();
    (true, committed, latest)
  }
}
