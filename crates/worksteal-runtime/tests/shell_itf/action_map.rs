//! Shell 境界 Quint モデル（`shell_delivery_stop.qnt`）の `mbt::actionTaken`・`mbt::nondetPicks` を
//! 明示的な `ShellAction` へ復号する対応表。未対応アクションおよび必須選択値の欠落は必ずエラーとする。

use std::collections::BTreeMap;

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

/// Shell 境界 Quint モデルのアクション（全 16 種）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellAction {
  /// シナリオ 1/2：成否不明の旧起動（gen=1）を仕込む。
  SeedUnknownOldLaunch(ExternalFact),
  /// シナリオ 1：照合不可の間は保留を維持する。
  HoldUnknownStart,
  /// シナリオ 1/2：旧 Run を照合する。
  ReconcileOldRun,
  /// シナリオ 2：未起動または停止確認後に新世代（gen=2）への再割当を許可する。
  AllowReassign,
  /// 起動前照合（`task-list`）を開始する。
  BeginTaskList(u64),
  /// 外部起動要求（`worker-start`）を送信する。
  RequestStart(u64),
  /// 外部起動結果が判明する。
  ResolveExternalStart(u64),
  /// 判明した起動結果を SQLite へ確定する。
  CommitDeliveryToDb(u64),
  /// シナリオ 2：遅れた旧世代の結果が到着する。
  DeliverLateOldResult(u64),
  /// シナリオ 3a：DB 確定前に再起動する。
  RestartBeforeDbCommit(bool),
  /// シナリオ 3a：DB 確定前再起動後の外部照合。
  ReconcilePendingCommit,
  /// シナリオ 3b：DB 確定後に再起動する。
  RestartAfterDbCommit,
  /// シナリオ 4/5：`task-list` 中または `worker-start` 中に停止要求を受信する。
  RequestStop,
  /// シナリオ 4：`task-list` 中の停止要求を受けて `worker-start` を開始せず停止する。
  AbortBeforeWorkerStart,
  /// シナリオ 5：`worker-start` 開始後の停止要求で SQLite 確定完了後に停止する。
  FinishStopAfterCommit,
  /// シナリオ 5：停止後に SQLite を再オープンして確定結果を読み出す。
  ReopenDbAfterStop,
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

  fn uint(&self, name: &str) -> Result<u64, String> {
    let value = self.chosen.get(name).copied().ok_or_else(|| format!("missing required nondet pick `{name}`"))?;
    value.uint()
  }

  fn flag(&self, name: &str) -> Result<bool, String> {
    let value = self.chosen.get(name).copied().ok_or_else(|| format!("missing required nondet pick `{name}`"))?;
    value.bool()
  }

  fn tag(&self, name: &str) -> Result<&'a str, String> {
    let value = self.chosen.get(name).copied().ok_or_else(|| format!("missing required nondet pick `{name}`"))?;
    value.unit_tag()
  }
}

/// ITF 状態（`Enabled`）から `mbt::actionTaken` と `mbt::nondetPicks` を厳格に復号する。
pub fn decode_action(state: &ItfState) -> Result<ShellAction, String> {
  let ItfState::Enabled { action, picks, .. } = state else {
    return Err("cannot decode action from Disabled ITF state".to_string());
  };
  let action_name = action.as_deref().ok_or_else(|| "missing mbt::actionTaken in ITF state".to_string())?;
  let pick_map = PickMap::parse(picks.as_ref())?;
  decode_named_action(action_name, &pick_map)
}

fn decode_named_action(name: &str, picks: &PickMap<'_>) -> Result<ShellAction, String> {
  if let Some(action) = decode_delivery_action(name, picks)? {
    return Ok(action);
  }
  if let Some(action) = decode_lifecycle_action(name, picks)? {
    return Ok(action);
  }
  Err(format!("unsupported Shell ITF action: {name}"))
}

fn decode_delivery_action(name: &str, picks: &PickMap<'_>) -> Result<Option<ShellAction>, String> {
  let action = match name {
    | "seedUnknownOldLaunch" => ShellAction::SeedUnknownOldLaunch(ExternalFact::from_tag(picks.tag("extFact")?)?),
    | "holdUnknownStart" => ShellAction::HoldUnknownStart,
    | "reconcileOldRun" => ShellAction::ReconcileOldRun,
    | "allowReassign" => ShellAction::AllowReassign,
    | "beginTaskList" => ShellAction::BeginTaskList(picks.uint("gen")?),
    | "requestStart" => ShellAction::RequestStart(picks.uint("gen")?),
    | "resolveExternalStart" => ShellAction::ResolveExternalStart(picks.uint("gen")?),
    | "commitDeliveryToDb" => ShellAction::CommitDeliveryToDb(picks.uint("gen")?),
    | _ => return Ok(None),
  };
  Ok(Some(action))
}

fn decode_lifecycle_action(name: &str, picks: &PickMap<'_>) -> Result<Option<ShellAction>, String> {
  let action = match name {
    | "deliverLateOldResult" => ShellAction::DeliverLateOldResult(picks.uint("oldGen")?),
    | "restartBeforeDbCommit" => ShellAction::RestartBeforeDbCommit(picks.flag("extAlreadyStarted")?),
    | "reconcilePendingCommit" => ShellAction::ReconcilePendingCommit,
    | "restartAfterDbCommit" => ShellAction::RestartAfterDbCommit,
    | "requestStop" => ShellAction::RequestStop,
    | "abortBeforeWorkerStart" => ShellAction::AbortBeforeWorkerStart,
    | "finishStopAfterCommit" => ShellAction::FinishStopAfterCommit,
    | "reopenDbAfterStop" => ShellAction::ReopenDbAfterStop,
    | _ => return Ok(None),
  };
  Ok(Some(action))
}
