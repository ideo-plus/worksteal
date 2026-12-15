//! 静的ステップ表（`main/<test>.steps.json`）の字句の解析。未知の action 名・列挙子名は即エラー。

use std::path::Path;

use serde_json::Value;
use worksteal_domain::PriorityTier;

use crate::action_call::ActionCall;
use crate::observation_kind::ObservationKind;
use crate::quint_tags::QuintTags;
use crate::quint_worktree::QuintWorktree;

/// 主コーパスの 1 ステップ（`.fail()` なら `expect_fail`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepArgs {
  /// 呼び出し。
  pub call: ActionCall,
  /// `.fail()` が付いているか。
  pub expect_fail: bool,
}

impl StepArgs {
  /// ステップ表のファイルを読む。
  pub fn load_table(path: &Path) -> Result<Vec<Self>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let json: Value = serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    let Some(Value::Array(steps)) = json.get("steps") else { return Err(format!("{}: missing steps", path.display())) };
    steps.iter().map(Self::parse_entry).collect()
  }

  fn parse_entry(entry: &Value) -> Result<Self, String> {
    let action = entry.get("action").and_then(Value::as_str).ok_or("step without action")?;
    let expect_fail = entry.get("expect_fail").and_then(Value::as_bool).ok_or("step without expect_fail")?;
    let args = entry
      .get("args")
      .and_then(Value::as_array)
      .ok_or("step without args")?
      .iter()
      .map(|arg| arg.as_str().map(str::to_string).ok_or_else(|| format!("argument is not a lexeme: {arg}")))
      .collect::<Result<Vec<_>, _>>()?;
    Ok(Self { call: Self::parse_call(action, &args)?, expect_fail })
  }

  /// action 名と字句の引数から呼び出しを組む。
  pub fn parse_call(action: &str, args: &[String]) -> Result<ActionCall, String> {
    let a = Lexemes { action, args };
    let call = match action {
      | "enqueueTask" => ActionCall::EnqueueTask {
        key: a.int(0)?,
        repo: a.int(1)?,
        issues: a.int_set(2)?,
        parent: a.option_int(3)?,
        fallback: a.priority(4)?,
        worktree: QuintWorktree::parse(a.tag(5)?)?,
        safe4: a.bool(6)?,
      },
      | "syncGitHubCloseIssue" => ActionCall::SyncGitHubCloseIssue(a.int(0)?),
      | "syncGitHubAddBlocker" => ActionCall::SyncGitHubAddBlocker(a.int(0)?, a.int(1)?),
      | "setTaskExcluded" => ActionCall::SetTaskExcluded(a.int(0)?, a.bool(1)?, a.bool(2)?),
      | "reprioritizeTask" => ActionCall::ReprioritizeTask(a.int(0)?, a.priority(1)?),
      | "promoteStalePr" => ActionCall::PromoteStalePr(a.int(0)?),
      | "pushToLocalDeque" => ActionCall::PushToLocalDeque(a.int(0)?, a.int(1)?),
      | "assignTask" => ActionCall::AssignTask(a.int(0)?, a.int(1)?),
      | "dryRunEvaluate" => ActionCall::DryRunEvaluate(a.int(0)?, a.int(1)?),
      | "stealTask" => ActionCall::StealTask(a.int(0)?, a.int(1)?, a.int(2)?),
      | "attachPr" => ActionCall::AttachPr(a.int(0)?, a.int(1)?, a.int(2)?, a.int(3)?),
      | "updateWorktreeState" => {
        ActionCall::UpdateWorktreeState(a.int(0)?, QuintWorktree::parse(a.tag(1)?)?, a.bool(2)?)
      },
      | "heartbeatExtend" => ActionCall::HeartbeatExtend(a.int(0)?, a.bool(1)?, a.bool(2)?),
      | "heartbeatObserveIdle" => ActionCall::HeartbeatObserveIdle(a.int(0)?),
      | "heartbeatFastFail" => ActionCall::HeartbeatFastFail(a.int(0)?, QuintTags::fast_fail_signal(a.tag(1)?)?),
      | "heartbeatExpireLease" => ActionCall::HeartbeatExpireLease(a.int(0)?),
      | "cooldownExpire" => ActionCall::CooldownExpire(a.int(0)?),
      | "reportComplete" => ActionCall::ReportComplete(a.int(0)?, a.int(1)?, a.int(2)?),
      | "verifyPushGate" => ActionCall::VerifyPushGate(a.int(0)?, a.int(1)?),
      | "observeGitHub" => {
        a.arity(6)?;
        ActionCall::ObserveGitHub {
          key: a.int(0)?,
          kind: Some(ObservationKind::parse(a.tag(1)?)?),
          seq: a.int(2)?,
          obs_time: a.int(3)?,
          wh_id: a.int(4)?,
          is_poll: a.bool(5)?,
        }
      },
      | "checkIssueCloseGrace" => ActionCall::CheckIssueCloseGrace(a.int(0)?),
      | "requestRestrictedAction" => ActionCall::RequestRestrictedAction(a.int(0)?, QuintTags::restricted(a.tag(1)?)?),
      | "manualResolveEscalated" => ActionCall::ManualResolveEscalated(a.int(0)?, a.bool(1)?),
      | "setGlobalPause" => ActionCall::SetGlobalPause(a.bool(0)?),
      | "setRepoPause" => ActionCall::SetRepoPause(a.int(0)?, a.bool(1)?),
      | "setDryRun" => ActionCall::SetDryRun(a.bool(0)?),
      | "reloadRepoConfig" => {
        ActionCall::ReloadRepoConfig(a.int(0)?, a.int(1)?, QuintTags::policy(a.tag(2)?)?, a.bool(3)?)
      },
      | "updateHostResources" => ActionCall::UpdateHostResources(a.int(0)?, a.int(1)?, a.int(2)?),
      | "recoverWorker" => ActionCall::RecoverWorker(a.int(0)?),
      | "daemonRestart" => ActionCall::DaemonRestart,
      | "advanceTime" => ActionCall::AdvanceTime(a.int(0)?),
      | "dryRunEvaluateSteal" => ActionCall::DryRunEvaluateSteal(a.int(0)?, a.int(1)?, a.int(2)?),
      | "beginPlanRound" => ActionCall::BeginPlanRound,
      | "setObserveMode" => ActionCall::SetObserveMode(a.bool(0)?),
      | other => return Err(format!("unknown action {other}")),
    };
    a.arity(expected_arity(&call))?;
    Ok(call)
  }
}

const fn expected_arity(call: &ActionCall) -> usize {
  match call {
    | ActionCall::EnqueueTask { .. } => 7,
    | ActionCall::ObserveGitHub { .. } => 6,
    | ActionCall::AttachPr(..) => 4,
    | ActionCall::StealTask(..)
    | ActionCall::DryRunEvaluateSteal(..)
    | ActionCall::SetTaskExcluded(..)
    | ActionCall::UpdateWorktreeState(..)
    | ActionCall::HeartbeatExtend(..)
    | ActionCall::ReportComplete(..)
    | ActionCall::UpdateHostResources(..) => 3,
    | ActionCall::ReloadRepoConfig(..) => 4,
    | ActionCall::SyncGitHubAddBlocker(..)
    | ActionCall::ReprioritizeTask(..)
    | ActionCall::PushToLocalDeque(..)
    | ActionCall::AssignTask(..)
    | ActionCall::DryRunEvaluate(..)
    | ActionCall::HeartbeatFastFail(..)
    | ActionCall::VerifyPushGate(..)
    | ActionCall::RequestRestrictedAction(..)
    | ActionCall::ManualResolveEscalated(..)
    | ActionCall::SetRepoPause(..) => 2,
    | ActionCall::DaemonRestart | ActionCall::BeginPlanRound => 0,
    | _ => 1,
  }
}

/// 1 ステップの字句の引数。
struct Lexemes<'a> {
  action: &'a str,
  args: &'a [String],
}

impl Lexemes<'_> {
  fn arity(&self, expected: usize) -> Result<(), String> {
    if self.args.len() == expected {
      Ok(())
    } else {
      Err(format!("{} takes {expected} arguments, got {:?}", self.action, self.args))
    }
  }

  fn get(&self, index: usize) -> Result<&str, String> {
    self.args.get(index).map(String::as_str).ok_or_else(|| format!("{}: missing argument {index}", self.action))
  }

  fn int(&self, index: usize) -> Result<u64, String> {
    let text = self.get(index)?;
    text.parse().map_err(|_| format!("{}: {text} is not an integer", self.action))
  }

  fn bool(&self, index: usize) -> Result<bool, String> {
    match self.get(index)? {
      | "true" => Ok(true),
      | "false" => Ok(false),
      | other => Err(format!("{}: {other} is not a bool", self.action)),
    }
  }

  fn tag(&self, index: usize) -> Result<&str, String> {
    let text = self.get(index)?;
    if text.chars().all(|c| c.is_ascii_alphanumeric()) && text.starts_with(|c: char| c.is_ascii_uppercase()) {
      Ok(text)
    } else {
      Err(format!("{}: {text} is not an enum tag", self.action))
    }
  }

  fn priority(&self, index: usize) -> Result<PriorityTier, String> {
    QuintTags::priority(self.tag(index)?)
  }

  fn int_set(&self, index: usize) -> Result<Vec<u64>, String> {
    let text = self.get(index)?;
    let inner =
      text.strip_prefix("Set(").and_then(|rest| rest.strip_suffix(')')).ok_or(format!("{text} is not a Set"))?;
    let mut out = inner
      .split(',')
      .map(str::trim)
      .filter(|item| !item.is_empty())
      .map(|item| item.parse().map_err(|_| format!("{text}: {item} is not an integer")))
      .collect::<Result<Vec<u64>, _>>()?;
    out.sort_unstable();
    out.dedup();
    Ok(out)
  }

  fn option_int(&self, index: usize) -> Result<Option<u64>, String> {
    let text = self.get(index)?;
    if text == "None" {
      return Ok(None);
    }
    let inner =
      text.strip_prefix("Some(").and_then(|rest| rest.strip_suffix(')')).ok_or(format!("{text} is not an Option"))?;
    inner.trim().parse().map(Some).map_err(|_| format!("{text} is not an Option[int]"))
  }
}

#[cfg(test)]
mod tests {
  use super::StepArgs;
  use crate::action_call::ActionCall;

  fn args(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|s| (*s).to_string()).collect()
  }

  #[test]
  fn lexemes_are_parsed_strictly() {
    let call =
      StepArgs::parse_call("enqueueTask", &args(&["1", "1", "Set(2, 1)", "Some(6)", "Normal", "WtNoPrClean", "true"]))
        .expect("enqueue");
    assert!(matches!(call, ActionCall::EnqueueTask { ref issues, parent: Some(6), .. } if issues == &vec![1, 2]));
    assert!(StepArgs::parse_call("teleportTask", &args(&["1"])).is_err(), "unknown action");
    assert!(StepArgs::parse_call("reprioritizeTask", &args(&["1", "Urgent"])).is_err(), "unknown tag");
    assert!(StepArgs::parse_call("assignTask", &args(&["1"])).is_err(), "arity");
    assert!(StepArgs::parse_call("daemonRestart", &[]).is_ok());
  }
}
