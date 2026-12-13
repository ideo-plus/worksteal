//! Shell 専用 ITF リプレイドライバ（`HarnessMirror` / `TraceReplay` とは独立）。
//!
//! 既存の `ItfTrace`・`ItfState`・`ItfValue` と `mbt::actionTaken` / `mbt::nondetPicks` を再利用し、
//! 偽 Orca（同期点・模擬時計）と実 SQLite（再オープン含む）に対して 1 ステップずつ再生・照合する。

use std::collections::BTreeMap;

use worksteal_domain::{IssueNumber, PriorityTier, RequestedAction, RestrictedAction, TimestampSecs, WorktreeState};
use worksteal_runtime::{
  ControlInput, ControlReply, IdempotencyKey, OrcaCliAdapter, ReportControl, RetrySchedule, RuntimeInput, TaskControl,
  TaskUlid, TimerInput, WorktreeInspection, WorktreePath,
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
  /// 論理世代（1, 2）→ 実 SQLite の `outbox_entries.idempotency_key`。
  gen_to_idempotency_key: BTreeMap<u64, String>,
  /// 現在進行中の論理世代。
  active_gen: u64,
  /// `worker-start` 開始後に停止要求を受けたか（シナリオ 5 で `drive_until(stop_at=60)` を通す判定）。
  stop_during_worker_start: bool,
  /// DB 確定前再起動時の外部実起動有無。
  pre_commit_restart_started: Option<bool>,
  /// DB 確定前再起動時点の偽 Orca 要求数（再配送回数を偽 Orca 履歴から独立算出するための基準点）。
  requests_at_pre_commit_restart: Option<u64>,
  /// DB 確定時点の偽 Orca 総要求数（確定後再要求回数を偽 Orca 履歴から独立算出するための基準点）。
  total_requests_at_commit: Option<u64>,
  /// 停止／再起動後に SQLite を再オープンして読み出した `(gen, dispatch_gen, key_gen)`。
  reopened_snapshot: Option<(u64, u64, u64)>,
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
      stop_during_worker_start: false,
      pre_commit_restart_started: None,
      requests_at_pre_commit_restart: None,
      total_requests_at_commit: None,
      reopened_snapshot: None,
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
    let clock = worksteal_runtime::FakeClock::new(worksteal_domain::TimestampSecs::new(now));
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
    self.env.reset_sim_clock()?;
    self.env.set_flag("hidden", true)?;
    self.env.set_flag("defer-outcome", false)?;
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
    self.env.boot_and_restart()
  }

  fn reconcile_old_run(&mut self) -> Result<(), String> {
    self.env.set_flag("hidden", false)?;
    self.env.advance_clock(60);
    Ok(())
  }

  fn allow_reassign(&mut self) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    let tree_path =
      WorktreePath::parse(&self.env.dir.path().join("worktrees/verified-old")).map_err(|e| format!("tree: {e}"))?;
    // 運用者の `acknowledge-orca-run` に相当：旧世代の未完了 Launch 行を dead_letter 化し確認済み作業ツリーを反映する。
    if let Some(old_key) = self.gen_to_idempotency_key.get(&1).cloned() {
      self.env.acknowledge_old_launch_dead_letter(&old_key, &tree_path)?;
      self.env.boot_and_restart()?;
    }
    let escalate = ControlInput::Task(TaskControl::RequestRestricted {
      repo: FakeOrcaSyncEnv::repo_id()?,
      task: task.clone(),
      action: RequestedAction::Restricted(RestrictedAction::ForcePush),
    });
    self.env.drive(RuntimeInput::Control(escalate), None)?;
    let recover = ControlInput::Task(TaskControl::RecoverEscalated { repo: FakeOrcaSyncEnv::repo_id()?, task });
    self.env.drive(RuntimeInput::Control(recover), None)?;
    self.env.advance_clock(3600);
    self.env.drive(RuntimeInput::Timer(TimerInput::CooldownSweep), None)?;
    // CooldownSweep 後の最新時刻で、確認済み旧作業ツリーのクリーン検査結果を登録する。
    let clean = WorktreeInspection {
      state: WorktreeState::NoPrClean,
      unpushed_safe: true,
      inspected_at: TimestampSecs::new(self.env.now),
      pushed_branch: None,
    };
    self.env.git.set_inspection(tree_path, clean.clone());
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
    self.active_gen = 2;
    Ok(())
  }

  fn begin_task_list(&mut self, generation: u64) -> Result<(), String> {
    let _task = self.ensure_task_enqueued()?;
    self.active_gen = generation;
    self.env.reset_sim_clock()?;
    self.env.set_flag("fail-start", false)?;
    self.env.set_flag("lose", false)?;
    self.env.set_flag("hidden", false)?;
    self.env.set_flag("defer-outcome", false)?;
    self.stop_during_worker_start = false;
    Ok(())
  }

  fn request_start(&mut self, generation: u64) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    self.active_gen = generation;
    self.env.reset_sim_clock()?;
    // 遷移 1/3（外部起動要求）：`defer-outcome`・`lose`・`hidden` を立て、要求履歴のみ記録して
    // 外部結果判明（`starts`）と SQLite 確定は次遷移へ分離する（`drive_until` で `dispatch_held` にしない）。
    self.env.set_flag("defer-outcome", true)?;
    self.env.set_flag("gate-down", true)?;
    self.env.set_flag("lose", true)?;
    self.env.set_flag("hidden", true)?;
    if self.pre_commit_restart_started == Some(false) {
      self.env.advance_clock(RetrySchedule::MAX_BACKOFF_SECS);
      // `s4` の `task-list` 途中停止で残った `InFlight` を `Restarted` で `FailedRetry` へ戻し、実 `Deliver(Launch)` を再送する。
      self.env.boot_and_restart()?;
    } else {
      // 再割当後（gen=2）は 1 回目の ScheduleRound で作業ツリー検査、2 回目で新世代の起動要求を送る。
      if generation == 2 {
        self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), None)?;
      }
      self.env.reset_sim_clock()?;
      self.env.drive(RuntimeInput::Timer(TimerInput::ScheduleRound), None)?;
    }
    self.env.set_flag("lose", false)?;
    self.env.set_flag("defer-outcome", false)?;
    self.env.set_flag("hidden", false)?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let latest = rows.last().ok_or_else(|| "request_start missing dispatch row".to_string())?;
    let key = self.register_gen_marker(generation, &task, latest.epoch)?;
    self.env.write_listing_marker(&key)?;
    Ok(())
  }

  fn resolve_external_start(&mut self, generation: u64) -> Result<(), String> {
    // 遷移 2/3（外部結果判明）：`worker-start` の外部結果が判明した時点で偽 Orca の `starts` へ確定記録する。
    let marker =
      self.gen_to_marker.get(&generation).cloned().ok_or_else(|| format!("missing marker for gen={generation}"))?;
    self.env.record_external_start_resolved(&marker)?;
    self.env.set_flag("gate-down", false)?;
    Ok(())
  }

  fn commit_delivery_to_db(&mut self, generation: u64) -> Result<(), String> {
    self.env.set_flag("gate-down", false)?;
    self.env.set_flag("hidden", false)?;
    self.env.set_flag("marked", true)?;
    self.env.reset_sim_clock()?;
    self.env.advance_clock(RetrySchedule::MAX_BACKOFF_SECS);
    // シナリオ 5（worker-start 開始後の停止要求）では実ランタイムの `drive_until` 停止同期点を通して確定する。
    // `list`(59s) + `workers`(1s) + `record`(29s) = 89s（launchd 猶予内）で停止し、SQLite 確定を完了する。
    let stop_at = self.stop_during_worker_start.then_some(89_u64);
    self.env.drive(RuntimeInput::Timer(TimerInput::OutboxDue), stop_at)?;
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let epoch = self.gen_to_epoch.get(&generation).copied().ok_or_else(|| format!("unknown gen {generation}"))?;
    let committed = rows
      .iter()
      .find(|r| r.epoch == epoch && r.dispatch_id.is_some() && r.outbox_status.as_deref() == Some("delivered"));
    if committed.is_none() {
      return Err(format!("SQLite commit missing for gen={generation} (epoch={epoch})"));
    }
    let history = self.env.read_orca_history(&self.gen_to_marker)?;
    self.total_requests_at_commit = Some(history.requests.values().sum());
    Ok(())
  }

  fn deliver_late_old_result(&mut self, old_gen: u64) -> Result<(), String> {
    let task = self.ensure_task_enqueued()?;
    let old_epoch = self.gen_to_epoch.get(&old_gen).copied().unwrap_or(old_gen);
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
    if ext_already_started {
      let marker = self
        .gen_to_marker
        .get(&self.active_gen)
        .cloned()
        .ok_or_else(|| format!("missing marker for active gen {}", self.active_gen))?;
      self.env.record_external_start_resolved(&marker)?;
    } else {
      let idempotency_key = self
        .gen_to_idempotency_key
        .get(&self.active_gen)
        .cloned()
        .ok_or_else(|| format!("missing idempotency key for active gen {}", self.active_gen))?;
      // 未起動クラッシュ経路：`OrcaStartUnconfirmed` ではなく `InFlight(last_error_code=NULL)` から復元させる。
      self.env.simulate_in_flight_crash(&idempotency_key)?;
      std::fs::write(self.env.dir.path().join("starts"), "").map_err(|e| format!("clear starts: {e}"))?;
    }
    let history = self.env.read_orca_history(&self.gen_to_marker)?;
    let current_reqs = history.requests.get(&self.active_gen).copied().unwrap_or(0);
    self.requests_at_pre_commit_restart = Some(current_reqs);
    self.env.core = None;
    Ok(())
  }

  fn reconcile_pending_commit(&mut self) -> Result<(), String> {
    let already_started = self.pre_commit_restart_started.ok_or_else(|| "no pending restart".to_string())?;
    self.env.reset_sim_clock()?;
    self.env.set_flag("hidden", !already_started)?;
    self.env.set_flag("gate-down", true)?;
    self.env.advance_clock(60);
    // 未起動経路では task-list 完了直後（1 秒）で停止し、後続の `requestStart`（OutboxDue）で実 `Deliver(Launch)` を発火させる。
    let stop_at = (!already_started).then_some(1_u64);
    self.env.boot_and_restart_until(stop_at)?;
    Ok(())
  }

  fn restart_after_db_commit(&mut self) -> Result<(), String> {
    self.env.advance_clock(60);
    self.env.boot_and_restart()?;
    self.reopen_db_after_stop()
  }

  fn request_stop(&mut self) {
    if !self.gen_to_epoch.is_empty() {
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
    let task = self.ensure_task_enqueued()?;
    let rows = self.env.read_sqlite_committed(&task)?;
    let committed =
      rows.iter().rev().find(|r| r.dispatch_id.is_some() && r.outbox_status.as_deref() == Some("delivered"));
    if let Some(row) = committed
      && let Some(generation) = self.epoch_to_gen(row.epoch)
      && let Some(key_gen) = self.idempotency_key_to_gen(row.idempotency_key.as_deref())
    {
      self.reopened_snapshot = Some((generation, generation, key_gen));
    }
    Ok(())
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
    let (fake_orca_readable, requests_by_gen, actual_starts_by_gen) = match history {
      | Ok(h) => (true, h.requests, h.actual_starts),
      | Err(_) => (false, BTreeMap::new(), BTreeMap::new()),
    };
    let (sqlite_readable, committed_gens, latest_commit) = self.observe_sqlite();
    let (db_committed_gen, db_committed_dispatch, db_committed_key) = match latest_commit {
      | Some((g, key_gen)) => (Some(g), Some(g), Some(key_gen)),
      | None => (None, None, None),
    };
    let (reopened_db_gen, reopened_db_dispatch, reopened_db_key) = match self.reopened_snapshot {
      | Some((g, d, k)) => (Some(g), Some(d), Some(k)),
      | None => (None, None, None),
    };
    let late_old_rejected_count = self.env.core.as_ref().map_or(0, |c| c.view().counters().stale_epoch_rejections);
    let redelivery_before_commit_count = match self.requests_at_pre_commit_restart {
      | Some(baseline) => requests_by_gen.get(&self.active_gen).copied().unwrap_or(0).saturating_sub(baseline),
      | None => 0,
    };
    let redelivery_after_commit_count = match self.total_requests_at_commit {
      | Some(baseline) => requests_by_gen.values().sum::<u64>().saturating_sub(baseline),
      | None => 0,
    };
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
      redelivery_before_commit_count,
      redelivery_after_commit_count,
      sqlite_readable,
      fake_orca_readable,
    }
  }

  fn observe_sqlite(&self) -> (bool, Vec<u64>, Option<(u64, u64)>) {
    let Some(task) = &self.task else {
      return (true, Vec::new(), None);
    };
    let Ok(rows) = self.env.read_sqlite_committed(task) else {
      return (false, Vec::new(), None);
    };
    let mut committed = Vec::new();
    let mut latest = None;
    for row in &rows {
      if row.dispatch_id.is_some()
        && row.outbox_status.as_deref() == Some("delivered")
        && let Some(generation) = self.epoch_to_gen(row.epoch)
        && let Some(key_gen) = self.idempotency_key_to_gen(row.idempotency_key.as_deref())
      {
        committed.push(generation);
        latest = Some((generation, key_gen));
      }
    }
    committed.sort_unstable();
    committed.dedup();
    (true, committed, latest)
  }
}
