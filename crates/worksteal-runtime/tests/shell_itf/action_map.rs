//! Shell 境界 Quint モデル（`shell_delivery_stop.qnt`）のアクションを
//! `mbt::actionTaken` / `mbt::nondetPicks` または `.steps.json` から `ShellAction` へ復号する対応表。
//! 未対応アクションおよび必須引数の欠落は必ずエラーとする。

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::itf_state::ItfState;
use crate::itf_value::ItfValue;

/// 外部（Orca）側の真実（照合まで Shell から区別不可）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalFact {
  /// 外部では未起動。
  NotStarted,
  /// 外部では稼働中。
  Running,
  /// 外部では終了済み。
  Exited,
}

impl ExternalFact {
  /// ITF の直和タグから復元する。
  pub fn from_tag(tag: &str) -> Result<Self, String> {
    match tag {
      | "ExtNotStarted" => Ok(Self::NotStarted),
      | "ExtRunning" => Ok(Self::Running),
      | "ExtExited" => Ok(Self::Exited),
      | other => Err(format!("unknown ExternalFact tag: {other}")),
    }
  }
}

/// Shell 境界 Quint モデルのアクション（全 22 種）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellAction {
  SeedUnknownOldLaunch(ExternalFact),
  HoldUnknownStart,
  ReconcileOldRun,
  OperatorConfirmNotStarted,
  ObserveStopUnknown,
  MonitorStopUnknown(bool),
  AllowReassign,
  BeginTaskList(u64),
  RequestStart(u64),
  ResolveExternalStart(u64),
  CommitDeliveryToDb(u64),
  DeliverLateOldResult(u64),
  RestartBeforeDbCommit(bool),
  RestartAfterExternalOutcomeBeforeDbCommit,
  ReconcilePendingCommit(bool),
  RestartAfterDbCommit,
  RequestStop,
  AbortBeforeWorkerStart,
  FinishStopAfterCommit,
  FinishStopPreservingUnconfirmed,
  RestartFromStoppedUnconfirmed(bool),
  ReopenDbAfterStop,
}

/// `scripts/gen_shell_itf_corpus.py` が出力する `.steps.json` の 1 ステップ。
#[derive(Debug, Clone, Deserialize)]
pub struct StepEntry {
  pub action: String,
  pub args: Vec<String>,
  pub expect_fail: bool,
}

/// `.steps.json` ファイル全体。
#[derive(Debug, Clone, Deserialize)]
pub struct StepTable {
  pub steps: Vec<StepEntry>,
}

/// `.steps.json` の 1 ステップを `ShellAction` へ復号する。
pub fn decode_step_entry(entry: &StepEntry) -> Result<ShellAction, String> {
  if let Some(action) = decode_step_delivery(&entry.action, &entry.args)? {
    return Ok(action);
  }
  if let Some(action) = decode_step_lifecycle(&entry.action, &entry.args)? {
    return Ok(action);
  }
  if let Some(action) = decode_mutant_action(&entry.action) {
    return Ok(action);
  }
  Err(format!("unsupported Shell step action: {}", entry.action))
}

fn decode_step_delivery(name: &str, args: &[String]) -> Result<Option<ShellAction>, String> {
  let action = match name {
    | "seedUnknownOldLaunch" => ShellAction::SeedUnknownOldLaunch(ExternalFact::from_tag(req_arg(args, 0)?)?),
    | "holdUnknownStart" => ShellAction::HoldUnknownStart,
    | "reconcileOldRun" => ShellAction::ReconcileOldRun,
    | "operatorConfirmNotStarted" => ShellAction::OperatorConfirmNotStarted,
    | "observeStopUnknown" => ShellAction::ObserveStopUnknown,
    | "monitorStopUnknown" => ShellAction::MonitorStopUnknown(parse_bool_arg(args, 0)?),
    | "allowReassign" => ShellAction::AllowReassign,
    | "beginTaskList" => ShellAction::BeginTaskList(parse_u64_arg(args, 0)?),
    | "requestStart" => ShellAction::RequestStart(parse_u64_arg(args, 0)?),
    | "resolveExternalStart" => ShellAction::ResolveExternalStart(parse_u64_arg(args, 0)?),
    | "commitDeliveryToDb" => ShellAction::CommitDeliveryToDb(parse_u64_arg(args, 0)?),
    | "deliverLateOldResult" => ShellAction::DeliverLateOldResult(parse_u64_arg(args, 0)?),
    | _ => return Ok(None),
  };
  Ok(Some(action))
}

fn decode_step_lifecycle(name: &str, args: &[String]) -> Result<Option<ShellAction>, String> {
  let action = match name {
    | "restartBeforeDbCommit" => ShellAction::RestartBeforeDbCommit(parse_bool_arg(args, 0)?),
    | "restartAfterExternalOutcomeBeforeDbCommit" => ShellAction::RestartAfterExternalOutcomeBeforeDbCommit,
    | "reconcilePendingCommit" => ShellAction::ReconcilePendingCommit(parse_bool_arg(args, 0)?),
    | "restartAfterDbCommit" => ShellAction::RestartAfterDbCommit,
    | "requestStop" => ShellAction::RequestStop,
    | "abortBeforeWorkerStart" => ShellAction::AbortBeforeWorkerStart,
    | "finishStopAfterCommit" => ShellAction::FinishStopAfterCommit,
    | "finishStopPreservingUnconfirmed" => ShellAction::FinishStopPreservingUnconfirmed,
    | "restartFromStoppedUnconfirmed" => ShellAction::RestartFromStoppedUnconfirmed(parse_bool_arg(args, 0)?),
    | "reopenDbAfterStop" => ShellAction::ReopenDbAfterStop,
    | _ => return Ok(None),
  };
  Ok(Some(action))
}

fn req_arg(args: &[String], index: usize) -> Result<&str, String> {
  args.get(index).map(String::as_str).ok_or_else(|| format!("missing step argument #{index}"))
}

fn parse_u64_arg(args: &[String], index: usize) -> Result<u64, String> {
  req_arg(args, index)?.parse::<u64>().map_err(|e| format!("invalid u64 arg #{index}: {e}"))
}

fn parse_bool_arg(args: &[String], index: usize) -> Result<bool, String> {
  match req_arg(args, index)? {
    | "true" => Ok(true),
    | "false" => Ok(false),
    | other => Err(format!("invalid bool arg #{index}: {other}")),
  }
}

/// `mbt::nondetPicks` レコードから `Some(...)` の選択値を引き出す。
struct PickMap<'a> {
  chosen: BTreeMap<&'a str, &'a ItfValue>,
}

impl<'a> PickMap<'a> {
  fn parse(picks: Option<&'a ItfValue>) -> Result<Self, String> {
    let Some(raw) = picks else {
      return Ok(Self { chosen: BTreeMap::new() });
    };
    let ItfValue::Record(fields) = raw else {
      return Err(format!("mbt::nondetPicks is not a record: {raw:?}"));
    };
    let mut chosen = BTreeMap::new();
    for (name, value) in fields {
      if let Some(inner) = value.option()? {
        chosen.insert(name.as_str(), inner);
      }
    }
    Ok(Self { chosen })
  }

  fn uint_or(&self, name: &str, fallback: u64) -> Result<u64, String> {
    match self.chosen.get(name).copied() {
      | Some(v) => v.uint(),
      | None => Ok(fallback),
    }
  }

  fn req_flag(&self, name: &str) -> Result<bool, String> {
    self.chosen.get(name).copied().ok_or_else(|| format!("missing required nondetPick `{name}`"))?.bool()
  }

  fn flag_or(&self, name: &str, fallback: bool) -> Result<bool, String> {
    match self.chosen.get(name).copied() {
      | Some(v) => v.bool(),
      | None => Ok(fallback),
    }
  }

  fn tag_or(&self, name: &str, fallback: &'a str) -> Result<&'a str, String> {
    match self.chosen.get(name).copied() {
      | Some(v) => v.unit_tag(),
      | None => Ok(fallback),
    }
  }
}

/// ITF 状態（`Enabled`）から `mbt::actionTaken` と `mbt::nondetPicks` を厳格に復号する。
/// ミュータント反例 ITF の `buggy*` アクションは対応する正規 Shell 操作へ写像し、実ランタイムとの差分を検出する。
pub fn decode_action(
  state: &ItfState,
  current_gen: u64,
  external_fact: ExternalFact,
  last_restart_found_running: bool,
) -> Result<ShellAction, String> {
  let ItfState::Enabled { action, picks, .. } = state else {
    return Err("cannot decode action from Disabled ITF state".to_string());
  };
  let action_name = action.as_deref().ok_or_else(|| "missing mbt::actionTaken in ITF state".to_string())?;
  let pick_map = PickMap::parse(picks.as_ref())?;
  if let Some(decoded) = decode_delivery_action(action_name, &pick_map, current_gen, external_fact)? {
    return Ok(decoded);
  }
  if let Some(decoded) = decode_lifecycle_action(action_name, &pick_map, last_restart_found_running)? {
    return Ok(decoded);
  }
  if let Some(decoded) = decode_mutant_action(action_name) {
    return Ok(decoded);
  }
  Err(format!("unsupported Shell ITF action: {action_name}"))
}

fn decode_delivery_action(
  name: &str,
  picks: &PickMap<'_>,
  current_gen: u64,
  external_fact: ExternalFact,
) -> Result<Option<ShellAction>, String> {
  let fallback_fact = match external_fact {
    | ExternalFact::NotStarted => "ExtNotStarted",
    | ExternalFact::Running => "ExtRunning",
    | ExternalFact::Exited => "ExtExited",
  };
  let action = match name {
    | "seedUnknownOldLaunch" => {
      ShellAction::SeedUnknownOldLaunch(ExternalFact::from_tag(picks.tag_or("extFact", fallback_fact)?)?)
    },
    | "holdUnknownStart" => ShellAction::HoldUnknownStart,
    | "reconcileOldRun" => ShellAction::ReconcileOldRun,
    | "operatorConfirmNotStarted" => ShellAction::OperatorConfirmNotStarted,
    | "observeStopUnknown" => ShellAction::ObserveStopUnknown,
    | "monitorStopUnknown" => ShellAction::MonitorStopUnknown(picks.flag_or("exitedNow", false)?),
    | "allowReassign" => ShellAction::AllowReassign,
    | "beginTaskList" => ShellAction::BeginTaskList(picks.uint_or("gen", current_gen)?),
    | "requestStart" => ShellAction::RequestStart(picks.uint_or("gen", current_gen)?),
    | "resolveExternalStart" => ShellAction::ResolveExternalStart(picks.uint_or("gen", current_gen)?),
    | "commitDeliveryToDb" => ShellAction::CommitDeliveryToDb(picks.uint_or("gen", current_gen)?),
    | "deliverLateOldResult" => ShellAction::DeliverLateOldResult(picks.uint_or("oldGen", 1)?),
    | _ => return Ok(None),
  };
  Ok(Some(action))
}

fn decode_lifecycle_action(
  name: &str,
  picks: &PickMap<'_>,
  last_restart_found_running: bool,
) -> Result<Option<ShellAction>, String> {
  let action = match name {
    | "restartBeforeDbCommit" => {
      ShellAction::RestartBeforeDbCommit(picks.flag_or("extAlreadyStarted", last_restart_found_running)?)
    },
    | "restartAfterExternalOutcomeBeforeDbCommit" => ShellAction::RestartAfterExternalOutcomeBeforeDbCommit,
    | "reconcilePendingCommit" => ShellAction::ReconcilePendingCommit(picks.req_flag("markerVisible")?),
    | "restartAfterDbCommit" => ShellAction::RestartAfterDbCommit,
    | "requestStop" => ShellAction::RequestStop,
    | "abortBeforeWorkerStart" => ShellAction::AbortBeforeWorkerStart,
    | "finishStopAfterCommit" => ShellAction::FinishStopAfterCommit,
    | "finishStopPreservingUnconfirmed" => ShellAction::FinishStopPreservingUnconfirmed,
    | "restartFromStoppedUnconfirmed" => {
      ShellAction::RestartFromStoppedUnconfirmed(picks.flag_or("extAlreadyStarted", last_restart_found_running)?)
    },
    | "reopenDbAfterStop" => ShellAction::ReopenDbAfterStop,
    | _ => return Ok(None),
  };
  Ok(Some(action))
}

/// 11 本の Quint ミュータント反例 ITF に現れる `buggy*` 遷移を、対応する正規 Shell 操作へ写像する。
fn decode_mutant_action(name: &str) -> Option<ShellAction> {
  let action = match name {
    | "buggyStartWhileUnknown" => ShellAction::HoldUnknownStart,
    | "buggyAutoReconcileNotStarted" => ShellAction::ReconcileOldRun,
    | "buggyRepeatStopAfterUnknown" => ShellAction::MonitorStopUnknown(false),
    | "buggyAcceptLateOldResult" => ShellAction::DeliverLateOldResult(1),
    | "buggyRedeliverAfterCommit" => ShellAction::RestartAfterDbCommit,
    | "buggyRequestStartIgnoringStop" => ShellAction::AbortBeforeWorkerStart,
    | "buggyImmediateStopWithoutCommit" => ShellAction::FinishStopAfterCommit,
    | "buggyAllowReassignWhileUnreconciledRestart" => ShellAction::AllowReassign,
    | "buggyRestartAfterOutcomeDoubleCount" => ShellAction::RestartAfterExternalOutcomeBeforeDbCommit,
    | "buggyStopDiscardingUnconfirmed" => ShellAction::FinishStopPreservingUnconfirmed,
    | "buggyStopKnownOutcomeKeepsKeyOnly" => ShellAction::FinishStopAfterCommit,
    | _ => return None,
  };
  Some(action)
}
