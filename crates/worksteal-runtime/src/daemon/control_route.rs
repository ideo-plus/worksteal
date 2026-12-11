//! 制御要求を核の入力へ写し、核の応答を `result` の JSON にする（状態の読み取りは `RuntimeView` だけ）。

use serde_json::{Map, Value, json};
use worksteal_domain::{DomainError, RequestedAction, TaskState};

use crate::{
  ConfigErrorCode, ConfigInput, ControlCommand, ControlErrorCode, ControlInput, ControlReply, ControlResponse,
  PoolControl, RepoId, ReportControl, RuntimeInput, RuntimeView, TaskControl, TaskUlid,
};

const STATES: [(TaskState, &str); 8] = [
  (TaskState::Blocked, "Blocked"),
  (TaskState::Queued, "Queued"),
  (TaskState::Assigned, "Assigned"),
  (TaskState::InMergeQueue, "InMergeQueue"),
  (TaskState::AwaitingIssueClose, "AwaitingIssueClose"),
  (TaskState::Cooldown, "Cooldown"),
  (TaskState::Completed, "Completed"),
  (TaskState::Escalated, "Escalated"),
];

/// `cmd` を核の入力の列にする（`status` は核を通さないので空）。`report_status` の `request_action` は、
/// 同じ世代の報告が受理された後でだけ問う（旧世代のワーカーがタスクをエスカレーションできないように）。
pub(crate) fn to_inputs(command: &ControlCommand) -> Vec<RuntimeInput> {
  if let ControlCommand::ReportStatus { repo, task, epoch, pr, request_action: Some(action) } = command {
    let fence = ReportControl::ReportStatus { repo: repo.clone(), task: task.clone(), epoch: *epoch, pr: None };
    let mut inputs = vec![RuntimeInput::Control(ControlInput::Report(fence))];
    if let Some(pr) = pr {
      let link = ReportControl::ReportStatus { repo: repo.clone(), task: task.clone(), epoch: *epoch, pr: Some(*pr) };
      inputs.push(RuntimeInput::Control(ControlInput::Report(link)));
    }
    let restricted = TaskControl::RequestRestricted {
      repo: repo.clone(),
      task: task.clone(),
      action: RequestedAction::Restricted(*action),
    };
    inputs.push(RuntimeInput::Control(ControlInput::Task(restricted)));
    return inputs;
  }
  to_input(command).into_iter().collect()
}

fn to_input(command: &ControlCommand) -> Option<RuntimeInput> {
  let control = match command.clone() {
    | ControlCommand::Enqueue { repo, issues, parent_issue, priority } => ControlInput::Task(TaskControl::Enqueue {
      repo,
      linked_issues: issues,
      parent_issue,
      blocked_by_issues: Vec::new(),
      priority,
    }),
    | ControlCommand::Exclude { repo, task } => ControlInput::Task(TaskControl::Exclude { repo, task }),
    | ControlCommand::Unexclude { repo, task } => ControlInput::Task(TaskControl::Unexclude { repo, task }),
    | ControlCommand::Reprioritize { repo, task, priority } => {
      ControlInput::Task(TaskControl::Reprioritize { repo, task, priority })
    },
    | ControlCommand::CompleteTask { repo, task } => ControlInput::Task(TaskControl::CompleteTask { repo, task }),
    | ControlCommand::RecoverTask { repo, task } => ControlInput::Task(TaskControl::RecoverEscalated { repo, task }),
    | ControlCommand::Pause { repo } => ControlInput::Pool(pause(repo, true)),
    | ControlCommand::Resume { repo } => ControlInput::Pool(pause(repo, false)),
    | ControlCommand::Reload => return Some(RuntimeInput::Config(ConfigInput::ReloadRequested)),
    | ControlCommand::Status { .. } => return None,
    | ControlCommand::VerifyEpoch { repo, task, epoch } => {
      ControlInput::Report(ReportControl::VerifyEpoch { repo, task, epoch })
    },
    | ControlCommand::ReportComplete { repo, task, epoch } => {
      ControlInput::Report(ReportControl::ReportComplete { repo, task, epoch, closed_issues: Vec::new() })
    },
    | ControlCommand::ReportStatus { repo, task, epoch, pr, .. } => {
      ControlInput::Report(ReportControl::ReportStatus { repo, task, epoch, pr })
    },
  };
  Some(RuntimeInput::Control(control))
}

fn pause(repo: Option<RepoId>, paused: bool) -> PoolControl {
  match (repo, paused) {
    | (Some(repo), true) => PoolControl::Pause { repo },
    | (Some(repo), false) => PoolControl::Resume { repo },
    | (None, paused) => PoolControl::SetGlobalPause { paused },
  }
}

/// 核の応答（最初の 1 件）を `cmd` ごとの `result` にする。応答がなければ `Internal`。
pub(crate) fn response(
  id: String,
  command: &ControlCommand,
  replies: &[ControlReply],
  view: &RuntimeView<'_>,
) -> ControlResponse {
  let Some(reply) = replies.first() else { return ControlResponse::error(Some(id), ControlErrorCode::Internal) };
  match reply {
    | ControlReply::Rejected(error) => ControlResponse::error(Some(id), ControlErrorCode::from_gateway(error)),
    | ControlReply::ReloadRejected(violations) => {
      let restart = violations.iter().any(|v| v.code == ConfigErrorCode::RestartRequired);
      let code = if restart { ControlErrorCode::RestartRequired } else { ControlErrorCode::ConfigInvalid };
      ControlResponse::error(Some(id), code)
    },
    | ControlReply::Reloaded(hash, changed) => {
      ControlResponse::ok(id, json!({ "config_hash": hash.to_hex(), "changed": changed }))
    },
    | ControlReply::EpochValid => ControlResponse::ok(id, json!({ "verified": true })),
    | ControlReply::Enqueued(task) => ControlResponse::ok(id, json!({ "task": task.as_str() })),
    | ControlReply::Accepted => ControlResponse::ok(id, accepted(command, view)),
    | ControlReply::Planned(_) | ControlReply::Metrics(_) => {
      ControlResponse::error(Some(id), ControlErrorCode::Internal)
    },
  }
}

fn accepted(command: &ControlCommand, view: &RuntimeView<'_>) -> Value {
  match command {
    | ControlCommand::Pause { repo } | ControlCommand::Resume { repo } => {
      json!({ "scope": repo.as_ref().map_or("global", RepoId::as_str) })
    },
    | ControlCommand::Exclude { repo, task }
    | ControlCommand::Unexclude { repo, task }
    | ControlCommand::Reprioritize { repo, task, .. }
    | ControlCommand::CompleteTask { repo, task }
    | ControlCommand::RecoverTask { repo, task } => {
      json!({ "task": task.as_str(), "state": state_of(view, repo, task) })
    },
    | ControlCommand::ReportComplete { repo, task, .. } | ControlCommand::ReportStatus { repo, task, .. } => {
      json!({ "state": state_of(view, repo, task) })
    },
    | _ => json!({}),
  }
}

fn state_of(view: &RuntimeView<'_>, repo: &RepoId, task: &TaskUlid) -> Option<&'static str> {
  let key = task.to_key();
  let state = pool_of(view, repo)?.tasks.iter().find(|t| t.key == key)?.state;
  state_name(state)
}

fn state_name(state: TaskState) -> Option<&'static str> {
  STATES.iter().find(|(s, _)| *s == state).map(|(_, name)| *name)
}

fn pool_of<'a>(view: &RuntimeView<'a>, repo: &RepoId) -> Option<&'a worksteal_domain::RepoPool> {
  view.scheduler().pools.iter().find(|pool| view.interns().repo_id(pool.repo_key) == Some(repo))
}

/// `status` の要約（プール・スロット・タスクの状態ごとの数。Issue の本文・秘密・パスは入れない）。
pub(crate) fn status(view: &RuntimeView<'_>, only: Option<&RepoId>) -> Result<Value, ControlErrorCode> {
  if let Some(repo) = only
    && pool_of(view, repo).is_none()
  {
    return Err(ControlErrorCode::Domain(DomainError::RepoNotFound));
  }
  let mut pools = Vec::new();
  for pool in &view.scheduler().pools {
    let Some(repo) = view.interns().repo_id(pool.repo_key) else { continue };
    if only.is_some_and(|only| only != repo) {
      continue;
    }
    let mut tasks = Map::new();
    for (state, name) in STATES {
      let count = pool.tasks.iter().filter(|task| task.state == state).count();
      tasks.insert(name.to_string(), json!(count));
    }
    pools.push(json!({
      "repo": repo.as_str(),
      "paused": pool.paused,
      "max_workers": pool.max_workers.get(),
      "busy": pool.busy_count(),
      "slots": pool.slots.len(),
      "tasks": tasks,
    }));
  }
  Ok(json!({
    "global_paused": view.scheduler().global_paused,
    "commit_seq": view.commit_seq(),
    "outbox_open": view.outbox().len(),
    "pools": pools,
  }))
}
