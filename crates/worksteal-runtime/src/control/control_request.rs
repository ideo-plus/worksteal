//! 制御ソケットの要求 1 行（`{"v":1,"id":…,"cmd":…,"args":{…}}`）の厳格なデコードとエンコード。

use std::collections::BTreeSet;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use worksteal_domain::{IssueNumber, PrNumber, PriorityTier, RestrictedAction};

use super::{ControlCommand, ControlErrorCode};
use crate::{RepoId, TaskUlid};

const VERSION: u64 = 1;
const MAX_ID_LEN: usize = 64;
const MAX_ISSUES: usize = 50;
const TOP_KEYS: [&str; 4] = ["v", "id", "cmd", "args"];
const TIERS: [(&str, PriorityTier); 4] = [
  ("merge-queue-recovery", PriorityTier::MergeQueueRecovery),
  ("stale-pr-recovery", PriorityTier::StalePrRecovery),
  ("bug-first", PriorityTier::BugFirst),
  ("normal", PriorityTier::Normal),
];
const ACTIONS: [(&str, RestrictedAction); 5] = [
  ("force-push", RestrictedAction::ForcePush),
  ("branch-protection-change", RestrictedAction::BranchProtectionChange),
  ("design-approval", RestrictedAction::DesignApproval),
  ("ci-workflow-change-approval", RestrictedAction::CiWorkflowChangeApproval),
  ("external-repo-operation", RestrictedAction::ExternalRepoOperation),
];

type Decoder = fn(Value) -> Option<ControlCommand>;

const COMMANDS: [(&str, Decoder); 13] = [
  ("enqueue", enqueue),
  ("exclude", |args| repo_task(args).map(|(repo, task)| ControlCommand::Exclude { repo, task })),
  ("unexclude", |args| repo_task(args).map(|(repo, task)| ControlCommand::Unexclude { repo, task })),
  ("reprioritize", reprioritize),
  ("complete_task", |args| repo_task(args).map(|(repo, task)| ControlCommand::CompleteTask { repo, task })),
  ("recover_task", |args| repo_task(args).map(|(repo, task)| ControlCommand::RecoverTask { repo, task })),
  ("pause", |args| optional_repo(args).map(|repo| ControlCommand::Pause { repo })),
  ("resume", |args| optional_repo(args).map(|repo| ControlCommand::Resume { repo })),
  ("reload", |args| args.as_object().is_some_and(Map::is_empty).then_some(ControlCommand::Reload)),
  ("status", |args| optional_repo(args).map(|repo| ControlCommand::Status { repo })),
  ("verify_epoch", |args| fenced(args).map(|(repo, task, epoch)| ControlCommand::VerifyEpoch { repo, task, epoch })),
  ("report_complete", |args| {
    fenced(args).map(|(repo, task, epoch)| ControlCommand::ReportComplete { repo, task, epoch })
  }),
  ("report_status", report_status),
];

/// 要求 1 件。`id` は応答にそのまま返す相関 ID（1〜64 バイトの表示可能 ASCII）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlRequest {
  /// 相関 ID。
  pub id: String,
  /// 中身。
  pub command: ControlCommand,
}

impl ControlRequest {
  /// 1 行（改行を除く）をデコードする。失敗は、読めた範囲の `id` と符号を返す。
  /// 判定の順：JSON の形 → `v` → `id`・余分なキー → `cmd` → `args`（`cmd` ごとの未知キーは拒否）。
  pub fn decode(line: &[u8]) -> Result<Self, (Option<String>, ControlErrorCode)> {
    let Ok(Value::Object(mut top)) = serde_json::from_slice::<Value>(line) else {
      return Err((None, ControlErrorCode::MalformedRequest));
    };
    let id = top.get("id").and_then(Value::as_str).filter(|id| valid_id(id)).map(str::to_string);
    if top.get("v").and_then(Value::as_u64) != Some(VERSION) {
      return Err((id, ControlErrorCode::UnsupportedVersion));
    }
    let Some(id) = id else { return Err((None, ControlErrorCode::MalformedRequest)) };
    if top.keys().any(|key| !TOP_KEYS.contains(&key.as_str())) {
      return Err((Some(id), ControlErrorCode::MalformedRequest));
    }
    let Some(Value::String(cmd)) = top.remove("cmd") else {
      return Err((Some(id), ControlErrorCode::MalformedRequest));
    };
    let Some((_, decoder)) = COMMANDS.iter().find(|(name, _)| *name == cmd) else {
      return Err((Some(id), ControlErrorCode::UnknownCommand));
    };
    let args = top.remove("args").unwrap_or_else(|| Value::Object(Map::new()));
    match decoder(args) {
      | Some(command) => Ok(Self { id, command }),
      | None => Err((Some(id), ControlErrorCode::MalformedRequest)),
    }
  }

  /// `<tier>` の名前（`merge-queue-recovery|stale-pr-recovery|bug-first|normal`）を引く（CLI の引数と共有）。
  pub fn tier_named(name: &str) -> Option<PriorityTier> {
    tier(name)
  }

  /// `report-status --request-action` の名前（`RestrictedAction` の 5 値）を引く（CLI の引数と共有）。
  pub fn action_named(name: &str) -> Option<RestrictedAction> {
    ACTIONS.iter().find(|(n, _)| *n == name).map(|(_, action)| *action)
  }

  /// 1 行（改行なし）にエンコードする（クライアント側）。
  pub fn encode(&self) -> String {
    json!({ "v": VERSION, "id": self.id, "cmd": self.command.name(), "args": args_of(&self.command) }).to_string()
  }
}

fn valid_id(id: &str) -> bool {
  !id.is_empty() && id.len() <= MAX_ID_LEN && id.bytes().all(|b| b.is_ascii_graphic())
}

fn typed<T: DeserializeOwned>(args: Value) -> Option<T> {
  serde_json::from_value(args).ok()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OptRepoArgs {
  repo: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoTaskArgs {
  repo: String,
  task: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PriorityArgs {
  repo: String,
  task: String,
  priority: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FencedArgs {
  repo: String,
  task: String,
  epoch: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnqueueArgs {
  repo: String,
  issues: Vec<u64>,
  parent_issue: Option<u64>,
  priority: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportStatusArgs {
  repo: String,
  task: String,
  epoch: u64,
  pr: Option<u64>,
  request_action: Option<String>,
}

fn ids(repo: &str, task: &str) -> Option<(RepoId, TaskUlid)> {
  Some((RepoId::parse(repo).ok()?, TaskUlid::parse(task).ok()?))
}

fn repo_task(args: Value) -> Option<(RepoId, TaskUlid)> {
  let args: RepoTaskArgs = typed(args)?;
  ids(&args.repo, &args.task)
}

fn optional_repo(args: Value) -> Option<Option<RepoId>> {
  let args: OptRepoArgs = typed(args)?;
  match args.repo {
    | Some(repo) => RepoId::parse(&repo).ok().map(Some),
    | None => Some(None),
  }
}

fn fenced(args: Value) -> Option<(RepoId, TaskUlid, u64)> {
  let args: FencedArgs = typed(args)?;
  let (repo, task) = ids(&args.repo, &args.task)?;
  Some((repo, task, args.epoch))
}

fn tier(name: &str) -> Option<PriorityTier> {
  TIERS.iter().find(|(n, _)| *n == name).map(|(_, tier)| *tier)
}

fn reprioritize(args: Value) -> Option<ControlCommand> {
  let args: PriorityArgs = typed(args)?;
  let (repo, task) = ids(&args.repo, &args.task)?;
  Some(ControlCommand::Reprioritize { repo, task, priority: tier(&args.priority)? })
}

fn enqueue(args: Value) -> Option<ControlCommand> {
  let args: EnqueueArgs = typed(args)?;
  let unique: BTreeSet<u64> = args.issues.iter().copied().collect();
  if args.issues.is_empty() || args.issues.len() > MAX_ISSUES || unique.len() != args.issues.len() {
    return None;
  }
  let issues = args.issues.into_iter().map(|n| IssueNumber::new(n).ok()).collect::<Option<Vec<_>>>()?;
  let parent_issue = match args.parent_issue {
    | Some(n) => Some(IssueNumber::new(n).ok()?),
    | None => None,
  };
  let priority = match args.priority {
    | Some(name) => tier(&name)?,
    | None => PriorityTier::Normal,
  };
  Some(ControlCommand::Enqueue { repo: RepoId::parse(&args.repo).ok()?, issues, parent_issue, priority })
}

fn report_status(args: Value) -> Option<ControlCommand> {
  let args: ReportStatusArgs = typed(args)?;
  let (repo, task) = ids(&args.repo, &args.task)?;
  let pr = match args.pr {
    | Some(n) => Some(PrNumber::new(n).ok()?),
    | None => None,
  };
  let request_action = match args.request_action {
    | Some(name) => Some(ControlRequest::action_named(&name)?),
    | None => None,
  };
  Some(ControlCommand::ReportStatus { repo, task, epoch: args.epoch, pr, request_action })
}

fn tier_name(priority: PriorityTier) -> &'static str {
  TIERS.iter().find(|(_, tier)| *tier == priority).map_or("normal", |(name, _)| name)
}

fn action_name(action: RestrictedAction) -> &'static str {
  ACTIONS.iter().find(|(_, a)| *a == action).map_or("force-push", |(name, _)| name)
}

fn args_of(command: &ControlCommand) -> Value {
  match command {
    | ControlCommand::Enqueue { repo, issues, parent_issue, priority } => json!({
      "repo": repo.as_str(),
      "issues": issues.iter().map(|n| n.get()).collect::<Vec<_>>(),
      "parent_issue": parent_issue.map(IssueNumber::get),
      "priority": tier_name(*priority),
    }),
    | ControlCommand::Exclude { repo, task }
    | ControlCommand::Unexclude { repo, task }
    | ControlCommand::CompleteTask { repo, task }
    | ControlCommand::RecoverTask { repo, task } => json!({ "repo": repo.as_str(), "task": task.as_str() }),
    | ControlCommand::Reprioritize { repo, task, priority } => {
      json!({ "repo": repo.as_str(), "task": task.as_str(), "priority": tier_name(*priority) })
    },
    | ControlCommand::Pause { repo } | ControlCommand::Resume { repo } | ControlCommand::Status { repo } => {
      json!({ "repo": repo.as_ref().map(RepoId::as_str) })
    },
    | ControlCommand::Reload => json!({}),
    | ControlCommand::VerifyEpoch { repo, task, epoch } | ControlCommand::ReportComplete { repo, task, epoch } => {
      json!({ "repo": repo.as_str(), "task": task.as_str(), "epoch": epoch })
    },
    | ControlCommand::ReportStatus { repo, task, epoch, pr, request_action } => json!({
      "repo": repo.as_str(), "task": task.as_str(), "epoch": epoch,
      "pr": pr.map(PrNumber::get), "request_action": request_action.map(action_name),
    }),
  }
}
