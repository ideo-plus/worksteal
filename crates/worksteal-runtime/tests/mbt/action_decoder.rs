//! 副コーパスの `mbt::actionTaken`＋`mbt::nondetPicks`＋前状態 → `ActionCall`（`step` の各分岐の写し）。
//!
//! `observeGitHub` の `ObsPrInMergeQueue`・`ObsPrDroppedFromMq`・`ObsPrMerged` は選ぶ値が同じ形で、種類は ITF に残らない。
//! 種類は次状態のタスクの主状態から推定する（`kind_candidates`）。候補が 1 つでなければ `None`（判定不能）。
//! 主状態が変わらないステップ（古い・重複した観測）は 3 種とも矛盾しないので `None` のまま、入力を送らずに
//! Rust の状態も変わらないことを確かめる（`Ignored`）。

use std::collections::BTreeMap;

use worksteal_domain::{PriorityTier, TaskState};

use crate::action_call::ActionCall;
use crate::itf_value::ItfValue;
use crate::observation_kind::ObservationKind;
use crate::quint_state::QuintState;
use crate::quint_tags::QuintTags;
use crate::quint_worktree::QuintWorktree;

/// 副コーパスの 1 ステップの復元。
pub struct ActionDecoder<'a> {
  picks: BTreeMap<&'a str, &'a ItfValue>,
  pre: &'a QuintState,
  post: &'a QuintState,
}

impl<'a> ActionDecoder<'a> {
  /// `picks` は `mbt::nondetPicks`（`Some` のものだけを使う）。
  pub fn new(picks: &'a ItfValue, pre: &'a QuintState, post: &'a QuintState) -> Result<Self, String> {
    let ItfValue::Record(fields) = picks else { return Err("nondetPicks is not a record".to_string()) };
    let mut chosen = BTreeMap::new();
    for (name, value) in fields {
      if let Some(inner) = value.option()? {
        chosen.insert(name.as_str(), inner);
      }
    }
    Ok(Self { picks: chosen, pre, post })
  }

  fn pick(&self, name: &str) -> Result<&'a ItfValue, String> {
    self.picks.get(name).copied().ok_or_else(|| format!("nondet {name} was not picked"))
  }

  fn int(&self, name: &str) -> Result<u64, String> {
    self.pick(name)?.uint()
  }

  fn flag(&self, name: &str) -> Result<bool, String> {
    self.pick(name)?.bool()
  }

  fn tag(&self, name: &str) -> Result<&'a str, String> {
    self.pick(name)?.unit_tag()
  }

  /// action 名から呼び出しを組む。未知の名前はエラー。
  pub fn decode(&self, action: &str) -> Result<ActionCall, String> {
    let call = match action {
      | "enqueueTask" => self.enqueue()?,
      | "syncGitHubCloseIssue" => ActionCall::SyncGitHubCloseIssue(self.int("i")?),
      | "syncGitHubAddBlocker" => ActionCall::SyncGitHubAddBlocker(self.int("i")?, self.int("b")?),
      | "setTaskExcluded" => ActionCall::SetTaskExcluded(self.int("k")?, self.flag("byLabel")?, self.flag("flag")?),
      | "reprioritizeTask" => ActionCall::ReprioritizeTask(self.int("k")?, QuintTags::priority(self.tag("prio")?)?),
      | "promoteStalePr" => ActionCall::PromoteStalePr(self.int("k")?),
      | "pushToLocalDeque" => ActionCall::PushToLocalDeque(self.int("w")?, self.int("k")?),
      | "assignTask" => ActionCall::AssignTask(self.int("w")?, self.int("k")?),
      | "dryRunEvaluate" => ActionCall::DryRunEvaluate(self.int("w")?, self.int("k")?),
      | "stealTask" => {
        let key = self.int("k")?;
        let old = self.pre.task(key)?.last_worker.ok_or("stealTask without last_worker")?;
        ActionCall::StealTask(self.int("newW")?, key, old)
      },
      | "attachPr" => self.attach_pr()?,
      | "updateWorktreeState" => {
        ActionCall::UpdateWorktreeState(self.int("k")?, QuintWorktree::parse(self.tag("wt")?)?, self.flag("safe4")?)
      },
      | "heartbeatExtend" => ActionCall::HeartbeatExtend(self.int("w")?, self.flag("hasWt")?, self.flag("hasHq")?),
      | "heartbeatObserveIdle" => ActionCall::HeartbeatObserveIdle(self.int("w")?),
      | "heartbeatFastFail" => {
        ActionCall::HeartbeatFastFail(self.int("w")?, QuintTags::fast_fail_signal(self.tag("sig")?)?)
      },
      | "heartbeatExpireLease" => ActionCall::HeartbeatExpireLease(self.int("w")?),
      | "cooldownExpire" => ActionCall::CooldownExpire(self.int("k")?),
      | "reportComplete" => ActionCall::ReportComplete(self.int("w")?, self.int("k")?, self.int("ep")?),
      | "verifyPushGate" => ActionCall::VerifyPushGate(self.int("k")?, self.int("ep")?),
      | "observeGitHub" => self.observe()?,
      | "checkIssueCloseGrace" => ActionCall::CheckIssueCloseGrace(self.int("k")?),
      | "requestRestrictedAction" => {
        ActionCall::RequestRestrictedAction(self.int("k")?, QuintTags::restricted(self.tag("act")?)?)
      },
      | "manualResolveEscalated" => ActionCall::ManualResolveEscalated(self.int("k")?, self.flag("toComp")?),
      | "setGlobalPause" => ActionCall::SetGlobalPause(self.flag("p")?),
      | "setRepoPause" => ActionCall::SetRepoPause(self.int("r")?, self.flag("p")?),
      | "setDryRun" => ActionCall::SetDryRun(self.flag("d")?),
      | "reloadRepoConfig" => ActionCall::ReloadRepoConfig(
        self.int("r")?,
        self.int("newMax")?,
        QuintTags::policy(self.tag("pol")?)?,
        self.flag("valid")?,
      ),
      | "updateHostResources" => {
        ActionCall::UpdateHostResources(self.int("kern")?, self.int("lean")?, self.int("apa")?)
      },
      | "recoverWorker" => ActionCall::RecoverWorker(self.int("w")?),
      | "daemonRestart" => ActionCall::DaemonRestart,
      | "advanceTime" => ActionCall::AdvanceTime(self.int("delta")?),
      | "dryRunEvaluateSteal" => {
        let key = self.int("k")?;
        let old = self.pre.task(key)?.last_worker.ok_or("dryRunEvaluateSteal without last_worker")?;
        ActionCall::DryRunEvaluateSteal(self.int("newW")?, key, old)
      },
      | "beginPlanRound" => ActionCall::BeginPlanRound,
      | "setObserveMode" => ActionCall::SetObserveMode(self.flag("o")?),
      | other => return Err(format!("unknown action {other}")),
    };
    Ok(call)
  }

  /// `enqueueTask` の 3 分岐は `i1`・`i2` の有無で決まる。
  fn enqueue(&self) -> Result<ActionCall, String> {
    let (key, repo) = (self.int("k")?, self.int("r")?);
    let (issues, parent, fallback) = match (self.picks.contains_key("i1"), self.picks.contains_key("i2")) {
      | (true, true) => {
        let mut issues = vec![self.int("i1")?, self.int("i2")?];
        issues.sort_unstable();
        issues.dedup();
        (issues, Some(6), PriorityTier::Normal)
      },
      | (true, false) => (vec![self.int("i1")?], None, QuintTags::priority(self.tag("prio")?)?),
      | (false, false) => (Vec::new(), None, PriorityTier::Normal),
      | (false, true) => return Err("enqueueTask picked i2 without i1".to_string()),
    };
    Ok(ActionCall::EnqueueTask { key, repo, issues, parent, fallback, worktree: QuintWorktree::NoPrClean, safe4: true })
  }

  /// `attachPr` の 2 分岐：`w` を選んだら世代 0 の分岐、選ばなければリースのワーカーと世代を前状態から導く。
  fn attach_pr(&self) -> Result<ActionCall, String> {
    let (key, pr) = (self.int("k")?, self.int("pr")?);
    if self.picks.contains_key("w") {
      return Ok(ActionCall::AttachPr(self.int("w")?, key, pr, 0));
    }
    let lease = self.pre.task(key)?.active_lease.ok_or("attachPr without a lease")?;
    Ok(ActionCall::AttachPr(lease.worker, key, pr, lease.epoch))
  }

  /// `observeGitHub`：`obsTime` を選んだら `ObsPrOpen`、そうでなければ次状態から種類を推定する。`obs_seq` と
  /// `webhook_id` は `step` と同じく、`freshSeq`・`freshWh` を選ばなければ 1、選べば前状態の次の値にする
  /// （`ObsPrOpen` 以外の分岐は常に次の値で、時刻は `now`）。
  fn observe(&self) -> Result<ActionCall, String> {
    let key = self.int("k")?;
    let is_poll = self.flag("isPoll")?;
    let next_seq = u64::try_from(self.pre.task(key)?.last_obs_seq + 1).map_err(|e| e.to_string())?;
    let next_wh = u64::try_from(self.pre.processed_webhook_ids.len() + 1).map_err(|e| e.to_string())?;
    if self.picks.contains_key("obsTime") {
      let seq = if self.flag("freshSeq")? { next_seq } else { 1 };
      let wh_id = if self.flag("freshWh")? { next_wh } else { 1 };
      let obs_time = self.int("obsTime")?;
      return Ok(ActionCall::ObserveGitHub { key, kind: Some(ObservationKind::Open), seq, obs_time, wh_id, is_poll });
    }
    let candidates = kind_candidates(self.pre.task(key)?.state, self.post.task(key)?.state);
    let kind = match candidates.as_slice() {
      | [only] => Some(*only),
      | _ => None,
    };
    Ok(ActionCall::ObserveGitHub { key, kind, seq: next_seq, obs_time: self.pre.now, wh_id: next_wh, is_poll })
  }
}

/// Quint の `observeGitHub` の 3 分岐（1297〜1357 行）のうち、前後の主状態と矛盾しないもの。主状態が変わらなければ空。
pub fn kind_candidates(before: TaskState, after: TaskState) -> Vec<ObservationKind> {
  let mut out = Vec::new();
  if before == TaskState::Assigned && after == TaskState::InMergeQueue {
    out.push(ObservationKind::InMergeQueue);
  }
  if before == TaskState::InMergeQueue && matches!(after, TaskState::Queued | TaskState::Escalated) {
    out.push(ObservationKind::DroppedFromMq);
  }
  if matches!(before, TaskState::InMergeQueue | TaskState::Assigned)
    && matches!(after, TaskState::Completed | TaskState::AwaitingIssueClose)
  {
    out.push(ObservationKind::Merged);
  }
  out
}

#[cfg(test)]
mod tests {
  use worksteal_domain::TaskState;

  use super::kind_candidates;
  use crate::observation_kind::ObservationKind;

  #[test]
  fn observation_kind_is_inferred_from_the_state_change() {
    assert_eq!(kind_candidates(TaskState::Assigned, TaskState::InMergeQueue), vec![ObservationKind::InMergeQueue]);
    assert_eq!(kind_candidates(TaskState::InMergeQueue, TaskState::Queued), vec![ObservationKind::DroppedFromMq]);
    assert_eq!(kind_candidates(TaskState::Assigned, TaskState::Completed), vec![ObservationKind::Merged]);
    assert!(kind_candidates(TaskState::Queued, TaskState::Queued).is_empty(), "an ignored observation fits every kind");
  }
}
