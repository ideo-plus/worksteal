//! ITF 状態から Shell 境界の期待値（`ShellExpectedState`）を厳格に読み取る。
//! 必須フィールドの欠落・型不一致・マップの重複キーは即座にエラーとする。

use std::collections::BTreeMap;

use crate::action_map::ExternalFact;
use crate::itf_state::ItfState;
use crate::itf_value::ItfValue;

/// Shell 境界の配送・停止フェーズ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellPhase {
  Idle,
  TaskListing,
  WorkerStarting,
  StartOutcomeKnown,
  Committed,
  Held,
  Stopped,
}

impl ShellPhase {
  fn from_tag(tag: &str) -> Result<Self, String> {
    match tag {
      | "PhaseIdle" => Ok(Self::Idle),
      | "PhaseTaskListing" => Ok(Self::TaskListing),
      | "PhaseWorkerStarting" => Ok(Self::WorkerStarting),
      | "PhaseStartOutcomeKnown" => Ok(Self::StartOutcomeKnown),
      | "PhaseCommitted" => Ok(Self::Committed),
      | "PhaseHeld" => Ok(Self::Held),
      | "PhaseStopped" => Ok(Self::Stopped),
      | other => Err(format!("unknown DeliveryPhase tag: {other}")),
    }
  }
}

/// Shell が照合を通じて獲得した知識。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKnowledge {
  Unknown,
  NotStarted,
  Alive,
  Exited,
  Started,
}

impl ShellKnowledge {
  fn from_tag(tag: &str) -> Result<Self, String> {
    match tag {
      | "KnowUnknown" => Ok(Self::Unknown),
      | "KnowNotStarted" => Ok(Self::NotStarted),
      | "KnowAlive" => Ok(Self::Alive),
      | "KnowExited" => Ok(Self::Exited),
      | "KnowStarted" => Ok(Self::Started),
      | other => Err(format!("unknown Knowledge tag: {other}")),
    }
  }
}

/// ITF 1 状態から抽出した期待値一式（`shell_delivery_stop.qnt` の全 31 状態変数）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellExpectedState {
  pub phase: ShellPhase,
  pub current_gen: u64,
  pub pending_delivery_key: u64,
  pub external_fact: ExternalFact,
  pub knowledge: ShellKnowledge,
  pub old_run_knowledge: ShellKnowledge,
  pub gen1_restart_unreconciled: bool,
  pub reassign_allowed: bool,
  pub stop_requested: bool,
  pub stop_during_task_list: bool,
  pub stop_during_worker_start: bool,
  pub requests_at_stop: u64,
  pub actual_starts_at_stop: u64,
  pub external_dispatch: Option<u64>,
  pub db_committed_gen: Option<u64>,
  pub db_committed_dispatch: Option<u64>,
  pub db_committed_key: Option<u64>,
  pub persisted_unconfirmed_key: Option<u64>,
  pub reopened_db_gen: Option<u64>,
  pub reopened_db_dispatch: Option<u64>,
  pub reopened_db_key: Option<u64>,
  pub committed_gens: Vec<u64>,
  pub requests_by_gen: BTreeMap<u64, u64>,
  pub actual_starts_by_gen: BTreeMap<u64, u64>,
  pub late_old_rejected_count: u64,
  pub restarts_before_commit: u64,
  pub restarts_after_commit: u64,
  pub redelivery_before_commit_count: u64,
  pub redelivery_count_at_last_restart: u64,
  pub last_restart_found_running: bool,
  pub redelivery_after_commit_count: u64,
  pub old_run_seeded: bool,
  pub operator_confirmed_not_started: bool,
  pub stop_unknown_active: bool,
  pub stop_worker_calls_after_unknown: u64,
  pub stop_unknown_notified: bool,
  pub stop_show_checks: u64,
  pub stop_confirmed_exited: bool,
}

impl ShellExpectedState {
  /// `ItfState::Enabled` から全必須変数を読み取る。欠落・型不正・重複キーはいずれも `Err`。
  pub fn from_itf(state: &ItfState) -> Result<Self, String> {
    let ItfState::Enabled { vars, .. } = state else {
      return Err("expected Enabled ITF state, got Disabled".to_string());
    };
    let reader = VarReader { vars };
    Ok(Self {
      phase: ShellPhase::from_tag(reader.tag("phase")?)?,
      current_gen: reader.uint("current_gen")?,
      pending_delivery_key: reader.uint("pending_delivery_key")?,
      external_fact: ExternalFact::from_tag(reader.tag("external_fact")?)?,
      knowledge: ShellKnowledge::from_tag(reader.tag("knowledge")?)?,
      old_run_knowledge: ShellKnowledge::from_tag(reader.tag("old_run_knowledge")?)?,
      gen1_restart_unreconciled: reader.flag("gen1_restart_unreconciled")?,
      reassign_allowed: reader.flag("reassign_allowed")?,
      stop_requested: reader.flag("stop_requested")?,
      stop_during_task_list: reader.flag("stop_during_task_list")?,
      stop_during_worker_start: reader.flag("stop_during_worker_start")?,
      requests_at_stop: reader.uint("requests_at_stop")?,
      actual_starts_at_stop: reader.uint("actual_starts_at_stop")?,
      external_dispatch: reader.opt_uint("external_dispatch")?,
      db_committed_gen: reader.opt_uint("db_committed_gen")?,
      db_committed_dispatch: reader.opt_uint("db_committed_dispatch")?,
      db_committed_key: reader.opt_uint("db_committed_key")?,
      persisted_unconfirmed_key: reader.opt_uint("persisted_unconfirmed_key")?,
      reopened_db_gen: reader.opt_uint("reopened_db_gen")?,
      reopened_db_dispatch: reader.opt_uint("reopened_db_dispatch")?,
      reopened_db_key: reader.opt_uint("reopened_db_key")?,
      committed_gens: reader.uint_set("committed_gens")?,
      requests_by_gen: reader.uint_map("requests_by_gen")?,
      actual_starts_by_gen: reader.uint_map("actual_starts_by_gen")?,
      late_old_rejected_count: reader.uint("late_old_rejected_count")?,
      restarts_before_commit: reader.uint("restarts_before_commit")?,
      restarts_after_commit: reader.uint("restarts_after_commit")?,
      redelivery_before_commit_count: reader.uint("redelivery_before_commit_count")?,
      redelivery_count_at_last_restart: reader.uint("redelivery_count_at_last_restart")?,
      last_restart_found_running: reader.flag("last_restart_found_running")?,
      redelivery_after_commit_count: reader.uint("redelivery_after_commit_count")?,
      old_run_seeded: reader.flag("old_run_seeded")?,
      operator_confirmed_not_started: reader.flag("operator_confirmed_not_started")?,
      stop_unknown_active: reader.flag("stop_unknown_active")?,
      stop_worker_calls_after_unknown: reader.uint("stop_worker_calls_after_unknown")?,
      stop_unknown_notified: reader.flag("stop_unknown_notified")?,
      stop_show_checks: reader.uint("stop_show_checks")?,
      stop_confirmed_exited: reader.flag("stop_confirmed_exited")?,
    })
  }

  /// 抽出済みの全 ITF 変数の基本整合を検証する（未読フィールドゼロ保証と壊れた ITF 検出を兼ねる）。
  pub fn verify_model_shape(&self) -> Result<(), String> {
    if self.current_gen == 0 || self.pending_delivery_key == 0 {
      return Err(format!("invalid generation/key: gen={}, key={}", self.current_gen, self.pending_delivery_key));
    }
    if self.stop_during_task_list && !self.stop_requested {
      return Err("stop_during_task_list=true requires stop_requested=true".to_string());
    }
    if self.stop_during_worker_start && !self.stop_requested {
      return Err("stop_during_worker_start=true requires stop_requested=true".to_string());
    }
    let _ = (
      self.phase,
      self.external_fact,
      self.knowledge,
      self.gen1_restart_unreconciled,
      self.reassign_allowed,
      self.requests_at_stop,
      self.actual_starts_at_stop,
      self.external_dispatch,
      self.restarts_before_commit,
      self.restarts_after_commit,
      self.redelivery_count_at_last_restart,
      self.old_run_seeded,
      self.stop_unknown_active,
      self.stop_unknown_notified,
      self.stop_show_checks,
      self.stop_confirmed_exited,
      self.last_restart_found_running,
    );
    Ok(())
  }
}

struct VarReader<'a> {
  vars: &'a BTreeMap<String, ItfValue>,
}

impl<'a> VarReader<'a> {
  fn get(&self, name: &str) -> Result<&'a ItfValue, String> {
    self.vars.get(name).ok_or_else(|| format!("missing required ITF variable `{name}`"))
  }

  fn uint(&self, name: &str) -> Result<u64, String> {
    self.get(name)?.uint().map_err(|e| format!("ITF `{name}`: {e}"))
  }

  fn flag(&self, name: &str) -> Result<bool, String> {
    self.get(name)?.bool().map_err(|e| format!("ITF `{name}`: {e}"))
  }

  fn tag(&self, name: &str) -> Result<&'a str, String> {
    self.get(name)?.unit_tag().map_err(|e| format!("ITF `{name}`: {e}"))
  }

  fn opt_uint(&self, name: &str) -> Result<Option<u64>, String> {
    let opt = self.get(name)?.option().map_err(|e| format!("ITF `{name}`: {e}"))?;
    opt.map(ItfValue::uint).transpose().map_err(|e| format!("ITF `{name}`: {e}"))
  }

  fn uint_set(&self, name: &str) -> Result<Vec<u64>, String> {
    self.get(name)?.uint_set().map_err(|e| format!("ITF `{name}`: {e}"))
  }

  fn uint_map(&self, name: &str) -> Result<BTreeMap<u64, u64>, String> {
    let entries = self.get(name)?.map().map_err(|e| format!("ITF `{name}`: {e}"))?;
    let mut out = BTreeMap::new();
    for (k, v) in entries {
      let key = k.uint().map_err(|e| format!("ITF `{name}` key: {e}"))?;
      let val = v.uint().map_err(|e| format!("ITF `{name}` val: {e}"))?;
      if out.insert(key, val).is_some() {
        return Err(format!("ITF `{name}` has duplicate map key {key}"));
      }
    }
    Ok(out)
  }
}

/// `ItfValue::field` の利用保証を兼ねたレコード読み取り補助。
pub fn read_record_field<'a>(value: &'a ItfValue, name: &str) -> Result<&'a ItfValue, String> {
  value.field(name)
}
