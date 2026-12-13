//! `outbox_entries.payload_json` の唯一の表現。配送内容をそのまま JSON にし、再起動後に同じ値へ戻す。

use serde::{Deserialize, Serialize};
use worksteal_domain::{AttemptCount, EscalationReason, FencingEpoch, IssueNumber, PrNumber, RestrictedAction};

use super::{InterruptOrder, LaunchOrder, OutboxPayload};
use crate::{
  ChildWorktreePlan, ConfigErrorCode, ConfigHash, DispatchId, EscalationChannel, FieldPath, IdempotencyKey,
  LieutenantMessage, LieutenantNotice, ModelName, RepoId, ReportedViolation, StoreError, TaskUlid, WorkerId,
  WorkerLaunch, WorktreeAssignment, WorktreeBase, WorktreeDisclosure, WorktreePath,
};

const COLUMN: &str = "outbox_entries.payload_json";

#[derive(Serialize, Deserialize)]
#[serde(tag = "type")]
enum Stored {
  Launch(StoredLaunch),
  Interrupt {
    channel: Option<crate::EscalationChannel>,
    target_bot: Option<String>,
    worker_id: String,
    task_ulid: String,
    stale_epoch: u64,
    dispatch_id: Option<String>,
    lookup_run: Option<String>,
  },
  Notice {
    channel: Option<crate::EscalationChannel>,
    target_bot: String,
    notice: StoredNotice,
  },
}

#[derive(Serialize, Deserialize)]
struct StoredLaunch {
  agent: Option<String>,
  orca_repo_id: String,
  worker_id: String,
  task_ulid: String,
  epoch: u64,
  resume: bool,
  model: String,
  worktree: StoredWorktree,
  record_start: bool,
  /// `issues`・`pr_number` は確定した時点のスナップショット。再試行で出し直すときも更新しないので、確定の後に
  /// PR が紐付いても起動指示文は `pr: なし` のまま出る（`serde(default)` は旧形式の行を読むため）。
  #[serde(default)]
  issues: Vec<u64>,
  #[serde(default)]
  pr_number: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind")]
enum StoredWorktree {
  Existing { path: String },
  ChildFromPr { pr_number: u64 },
  ChildFromPushedBranch { branch: String },
  ChildFromDefaultBranch,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind")]
enum StoredNotice {
  Escalated {
    task_ulid: String,
    reason: String,
    attempts: u8,
    pr_number: Option<u64>,
    unclosed_issues: Vec<u64>,
    /// 欄の欠けた行は読まない（`Option` の暗黙の `None` で「パス不明」と読み替えない）。
    #[serde(deserialize_with = "Option::deserialize")]
    worktree: Option<StoredDisclosure>,
  },
  Handover {
    task_ulid: String,
    old_worker: String,
    stale_epoch: u64,
    new_worker: String,
    new_epoch: u64,
  },
  ReloadFailed {
    attempted_hash: Option<String>,
    active_hash: String,
    violations: Vec<StoredViolation>,
  },
  StopUnconfirmed {
    task_ulid: String,
    dispatch_id: String,
  },
  StopRetryPending {
    task_ulid: String,
    dispatch_id: String,
  },
  LookupHeld {
    held_key: String,
    task_ulid: Option<String>,
    stop: bool,
    cause: String,
  },
  DeliveryAbandoned {
    abandoned_key: String,
    task_ulid: Option<String>,
    detail: String,
  },
  SnapshotUnavailable {
    task_ulid: String,
    failures: u32,
    detail: String,
  },
}

#[derive(Serialize, Deserialize)]
struct StoredDisclosure {
  path: String,
  channel: String,
}

#[derive(Serialize, Deserialize)]
struct StoredViolation {
  code: String,
  path: String,
  message: String,
}

/// 配送内容を JSON にする。
pub(crate) fn encode_payload(payload: &OutboxPayload) -> Result<String, StoreError> {
  serde_json::to_string(&stored(payload)).map_err(|e| StoreError::payload(&e))
}

/// 行の `repo_id` と JSON から配送内容を戻す。値域外は破損として拒否する。
pub(crate) fn decode_payload(key: &IdempotencyKey, repo: &RepoId, json: &str) -> Result<OutboxPayload, StoreError> {
  let stored: Stored = serde_json::from_str(json).map_err(|e| StoreError::payload(&e))?;
  match stored {
    | Stored::Launch(launch) => decode_launch(key, repo, launch),
    | Stored::Interrupt { channel, target_bot, worker_id, task_ulid, stale_epoch, dispatch_id, lookup_run } => {
      let dispatch = dispatch_id.map(|id| DispatchId::parse(&id).map_err(|_| corrupt(&id))).transpose()?;
      let order = InterruptOrder {
        repo: repo.clone(),
        channel,
        target_bot,
        worker: worker(&worker_id)?,
        lookup_run,
        dispatch,
        task: ulid(&task_ulid)?,
        stale_epoch: fencing(stale_epoch)?,
      };
      Ok(OutboxPayload::Interrupt(order))
    },
    | Stored::Notice { channel, target_bot, notice } => {
      let body = decode_notice(notice)?;
      Ok(OutboxPayload::Notice(LieutenantMessage {
        idempotency_key: key.clone(),
        repo: repo.clone(),
        channel,
        target_bot,
        body,
      }))
    },
  }
}

/// 起動命令の行を戻す。
fn decode_launch(key: &IdempotencyKey, repo: &RepoId, stored: StoredLaunch) -> Result<OutboxPayload, StoreError> {
  let task = ulid(&stored.task_ulid)?;
  let epoch = fencing(stored.epoch)?;
  let launch = WorkerLaunch {
    repo: repo.clone(),
    orca_repo_id: stored.orca_repo_id,
    worker: worker(&stored.worker_id)?,
    worktree: decode_worktree(stored.worktree, repo, &task, epoch)?,
    task,
    epoch,
    issues: stored.issues.into_iter().map(issue).collect::<Result<_, _>>()?,
    pr: stored.pr_number.map(pr).transpose()?,
    resume: stored.resume,
    model: model_name(&stored.model)?,
    idempotency_key: key.clone(),
  };
  Ok(OutboxPayload::Launch(LaunchOrder { agent: stored.agent, launch, record_start: stored.record_start }))
}

fn stored(payload: &OutboxPayload) -> Stored {
  match payload {
    | OutboxPayload::Launch(LaunchOrder { agent, launch, record_start }) => Stored::Launch(StoredLaunch {
      agent: agent.clone(),
      orca_repo_id: launch.orca_repo_id.clone(),
      worker_id: launch.worker.as_str().to_string(),
      task_ulid: launch.task.as_str().to_string(),
      epoch: launch.epoch.get(),
      resume: launch.resume,
      model: launch.model.as_str().to_string(),
      worktree: stored_worktree(&launch.worktree),
      record_start: *record_start,
      issues: launch.issues.iter().map(|issue| issue.get()).collect(),
      pr_number: launch.pr.map(PrNumber::get),
    }),
    | OutboxPayload::Interrupt(order) => Stored::Interrupt {
      channel: order.channel,
      target_bot: order.target_bot.clone(),
      worker_id: order.worker.as_str().to_string(),
      task_ulid: order.task.as_str().to_string(),
      stale_epoch: order.stale_epoch.get(),
      lookup_run: order.lookup_run.clone(),
      dispatch_id: order.dispatch.as_ref().map(|d| d.as_str().to_string()),
    },
    | OutboxPayload::Notice(message) => Stored::Notice {
      channel: message.channel,
      target_bot: message.target_bot.clone(),
      notice: stored_notice(&message.body),
    },
  }
}

fn stored_worktree(assignment: &WorktreeAssignment) -> StoredWorktree {
  match assignment {
    | WorktreeAssignment::Existing(path) => StoredWorktree::Existing { path: path.to_stored() },
    | WorktreeAssignment::NewChild(plan) => match &plan.base {
      | WorktreeBase::Pr(pr) => StoredWorktree::ChildFromPr { pr_number: pr.get() },
      | WorktreeBase::PushedBranch(branch) => StoredWorktree::ChildFromPushedBranch { branch: branch.clone() },
      | WorktreeBase::DefaultBranch => StoredWorktree::ChildFromDefaultBranch,
    },
  }
}

fn decode_worktree(
  stored: StoredWorktree,
  repo: &RepoId,
  task: &TaskUlid,
  epoch: FencingEpoch,
) -> Result<WorktreeAssignment, StoreError> {
  let base = match stored {
    | StoredWorktree::Existing { path } => {
      let parsed = WorktreePath::from_stored(&path).map_err(|_| corrupt(&path))?;
      return Ok(WorktreeAssignment::Existing(parsed));
    },
    | StoredWorktree::ChildFromPr { pr_number } => WorktreeBase::Pr(pr(pr_number)?),
    | StoredWorktree::ChildFromPushedBranch { branch } => WorktreeBase::PushedBranch(branch),
    | StoredWorktree::ChildFromDefaultBranch => WorktreeBase::DefaultBranch,
  };
  Ok(WorktreeAssignment::NewChild(ChildWorktreePlan { repo: repo.clone(), base, task: task.clone(), epoch }))
}

fn stored_notice(notice: &LieutenantNotice) -> StoredNotice {
  match notice {
    | LieutenantNotice::Escalated { task, reason, pr, unclosed_issues, worktree } => StoredNotice::Escalated {
      task_ulid: task.as_str().to_string(),
      reason: crate::storage::reason_code(*reason),
      attempts: match reason {
        | EscalationReason::PoisonPill { attempts } => attempts.get(),
        | _ => 0,
      },
      pr_number: pr.map(|p| p.get()),
      unclosed_issues: unclosed_issues.iter().map(|i| i.get()).collect(),
      worktree: worktree.as_ref().map(|disclosure| StoredDisclosure {
        path: disclosure.path.to_stored(),
        channel: channel_name(disclosure.channel).to_string(),
      }),
    },
    | LieutenantNotice::Handover { task, old_worker, stale_epoch, new_worker, new_epoch } => StoredNotice::Handover {
      task_ulid: task.as_str().to_string(),
      old_worker: old_worker.as_str().to_string(),
      stale_epoch: stale_epoch.get(),
      new_worker: new_worker.as_str().to_string(),
      new_epoch: new_epoch.get(),
    },
    | LieutenantNotice::ReloadFailed { attempted_hash, active_hash, violations } => StoredNotice::ReloadFailed {
      attempted_hash: attempted_hash.map(|h| h.to_hex()),
      active_hash: active_hash.to_hex(),
      violations: violations
        .iter()
        .map(|v| StoredViolation {
          code: v.code.as_str().to_string(),
          path: v.path.as_str().to_string(),
          message: v.message.clone(),
        })
        .collect(),
    },
    | LieutenantNotice::StopUnconfirmed { task, dispatch } => {
      StoredNotice::StopUnconfirmed { task_ulid: task.to_string(), dispatch_id: dispatch.to_string() }
    },
    | LieutenantNotice::StopRetryPending { task, dispatch } => {
      StoredNotice::StopRetryPending { task_ulid: task.to_string(), dispatch_id: dispatch.to_string() }
    },
    | LieutenantNotice::LookupHeld { held_key, task, stop, cause } => StoredNotice::LookupHeld {
      held_key: held_key.as_str().to_string(),
      task_ulid: task.as_ref().map(|t| t.as_str().to_string()),
      stop: *stop,
      cause: cause.name().to_string(),
    },
    | LieutenantNotice::DeliveryAbandoned { abandoned_key, task, detail } => StoredNotice::DeliveryAbandoned {
      abandoned_key: abandoned_key.as_str().to_string(),
      task_ulid: task.as_ref().map(|t| t.as_str().to_string()),
      detail: detail.clone(),
    },
    | LieutenantNotice::SnapshotUnavailable { task, failures, detail } => StoredNotice::SnapshotUnavailable {
      task_ulid: task.as_str().to_string(),
      failures: *failures,
      detail: detail.clone(),
    },
  }
}

fn decode_notice(stored: StoredNotice) -> Result<LieutenantNotice, StoreError> {
  match stored {
    | StoredNotice::Escalated { task_ulid, reason, attempts, pr_number, unclosed_issues, worktree } => {
      decode_escalated(&task_ulid, &reason, attempts, pr_number, unclosed_issues, worktree)
    },
    | StoredNotice::Handover { task_ulid, old_worker, stale_epoch, new_worker, new_epoch } => {
      decode_handover(&task_ulid, &old_worker, stale_epoch, &new_worker, new_epoch)
    },
    | StoredNotice::ReloadFailed { attempted_hash, active_hash, violations } => {
      decode_reload_failed(attempted_hash, &active_hash, violations)
    },
    | other => decode_operational_notice(other),
  }
}

fn decode_operational_notice(stored: StoredNotice) -> Result<LieutenantNotice, StoreError> {
  match stored {
    | StoredNotice::StopUnconfirmed { task_ulid, dispatch_id } => {
      let (task, dispatch) = decode_stop_target(&task_ulid, &dispatch_id)?;
      Ok(LieutenantNotice::StopUnconfirmed { task, dispatch })
    },
    | StoredNotice::StopRetryPending { task_ulid, dispatch_id } => {
      let (task, dispatch) = decode_stop_target(&task_ulid, &dispatch_id)?;
      Ok(LieutenantNotice::StopRetryPending { task, dispatch })
    },
    | StoredNotice::LookupHeld { held_key, task_ulid, stop, cause } => Ok(LieutenantNotice::LookupHeld {
      held_key: IdempotencyKey::parse(&held_key).map_err(|_| corrupt(&held_key))?,
      task: task_ulid.map(|t| ulid(&t)).transpose()?,
      stop,
      cause: crate::LookupCause::parse(&cause).ok_or_else(|| corrupt(&cause))?,
    }),
    | StoredNotice::DeliveryAbandoned { abandoned_key, task_ulid, detail } => Ok(LieutenantNotice::DeliveryAbandoned {
      abandoned_key: IdempotencyKey::parse(&abandoned_key).map_err(|_| corrupt(&abandoned_key))?,
      task: task_ulid.map(|t| ulid(&t)).transpose()?,
      detail,
    }),
    | StoredNotice::SnapshotUnavailable { task_ulid, failures, detail } => {
      Ok(LieutenantNotice::SnapshotUnavailable { task: ulid(&task_ulid)?, failures, detail })
    },
    | StoredNotice::Escalated { .. } | StoredNotice::Handover { .. } | StoredNotice::ReloadFailed { .. } => {
      Err(StoreError::SchemaMismatch)
    },
  }
}

fn decode_stop_target(task_ulid: &str, dispatch_id: &str) -> Result<(TaskUlid, DispatchId), StoreError> {
  let task = ulid(task_ulid)?;
  let dispatch = DispatchId::parse(dispatch_id).map_err(|_| corrupt(dispatch_id))?;
  Ok((task, dispatch))
}

fn decode_handover(
  task_ulid: &str,
  old_worker: &str,
  stale_epoch: u64,
  new_worker: &str,
  new_epoch: u64,
) -> Result<LieutenantNotice, StoreError> {
  Ok(LieutenantNotice::Handover {
    task: ulid(task_ulid)?,
    old_worker: worker(old_worker)?,
    stale_epoch: fencing(stale_epoch)?,
    new_worker: worker(new_worker)?,
    new_epoch: fencing(new_epoch)?,
  })
}

fn decode_escalated(
  task_ulid: &str,
  reason: &str,
  attempts: u8,
  pr_number: Option<u64>,
  unclosed_issues: Vec<u64>,
  worktree: Option<StoredDisclosure>,
) -> Result<LieutenantNotice, StoreError> {
  Ok(LieutenantNotice::Escalated {
    task: ulid(task_ulid)?,
    reason: escalation_reason(reason, attempts)?,
    pr: pr_number.map(pr).transpose()?,
    unclosed_issues: unclosed_issues.into_iter().map(issue).collect::<Result<_, _>>()?,
    worktree: worktree.map(disclosure).transpose()?,
  })
}

fn disclosure(stored: StoredDisclosure) -> Result<WorktreeDisclosure, StoreError> {
  let channel = EscalationChannel::CHOICES
    .iter()
    .find(|(name, _)| *name == stored.channel)
    .map(|(_, channel)| *channel)
    .ok_or_else(|| corrupt(&stored.channel))?;
  let path = WorktreePath::from_stored(&stored.path).map_err(|_| corrupt("worktree path"))?;
  Ok(WorktreeDisclosure { path, channel })
}

const fn channel_name(channel: EscalationChannel) -> &'static str {
  match channel {
    | EscalationChannel::OrcaMail => "orca-mail",
    | EscalationChannel::Stdout => "stdout",
  }
}

fn decode_reload_failed(
  attempted_hash: Option<String>,
  active_hash: &str,
  violations: Vec<StoredViolation>,
) -> Result<LieutenantNotice, StoreError> {
  Ok(LieutenantNotice::ReloadFailed {
    attempted_hash: attempted_hash.map(|h| hash(&h)).transpose()?,
    active_hash: hash(active_hash)?,
    violations: violations.into_iter().map(violation).collect::<Result<_, _>>()?,
  })
}

fn escalation_reason(code: &str, attempts: u8) -> Result<EscalationReason, StoreError> {
  let reason = match code {
    | "PoisonPill" => EscalationReason::PoisonPill { attempts: AttemptCount::new(attempts) },
    | "UnpushedDiffUnsafe" => EscalationReason::UnpushedDiffUnsafe,
    | "UnclosedIssuesAfterMerge" => EscalationReason::UnclosedIssuesAfterMerge,
    | "RestrictedAction:ForcePush" => EscalationReason::RestrictedAction(RestrictedAction::ForcePush),
    | "RestrictedAction:BranchProtectionChange" => {
      EscalationReason::RestrictedAction(RestrictedAction::BranchProtectionChange)
    },
    | "RestrictedAction:DesignApproval" => EscalationReason::RestrictedAction(RestrictedAction::DesignApproval),
    | "RestrictedAction:CiWorkflowChangeApproval" => {
      EscalationReason::RestrictedAction(RestrictedAction::CiWorkflowChangeApproval)
    },
    | "RestrictedAction:ExternalRepoOperation" => {
      EscalationReason::RestrictedAction(RestrictedAction::ExternalRepoOperation)
    },
    | other => return Err(corrupt(other)),
  };
  Ok(reason)
}

fn violation(stored: StoredViolation) -> Result<ReportedViolation, StoreError> {
  let code = ConfigErrorCode::from_name(&stored.code).ok_or_else(|| corrupt(&stored.code))?;
  Ok(ReportedViolation { code, path: FieldPath::from_raw(stored.path), message: stored.message })
}

fn ulid(text: &str) -> Result<TaskUlid, StoreError> {
  TaskUlid::parse(text).map_err(|_| corrupt(text))
}

fn worker(text: &str) -> Result<WorkerId, StoreError> {
  WorkerId::parse(text).map_err(|_| corrupt(text))
}

fn fencing(raw: u64) -> Result<FencingEpoch, StoreError> {
  FencingEpoch::new(raw).map_err(|_| corrupt(raw))
}

fn model_name(raw: &str) -> Result<ModelName, StoreError> {
  ModelName::parse(raw).map_err(|_| corrupt(raw))
}

fn pr(raw: u64) -> Result<PrNumber, StoreError> {
  PrNumber::new(raw).map_err(|_| corrupt(raw))
}

fn issue(raw: u64) -> Result<IssueNumber, StoreError> {
  IssueNumber::new(raw).map_err(|_| corrupt(raw))
}

fn hash(text: &str) -> Result<ConfigHash, StoreError> {
  ConfigHash::from_hex(text).ok_or_else(|| corrupt(text))
}

fn corrupt(value: impl ToString) -> StoreError {
  StoreError::Corrupt { column: COLUMN, value: value.to_string() }
}

#[cfg(test)]
mod tests {
  use std::os::unix::ffi::OsStrExt;
  use std::path::Path;

  use worksteal_domain::{
    AttemptCount, EscalationReason, FencingEpoch, IssueNumber, PrNumber, RestrictedAction, TaskKey,
  };

  use super::{decode_payload, encode_payload};
  use crate::{
    ChildWorktreePlan, ConfigErrorCode, ConfigHash, ConfigViolation, DispatchId, EscalationChannel, FieldPath,
    IdempotencyKey, InterruptOrder, LaunchOrder, LieutenantMessage, LieutenantNotice, ModelName, OutboxPayload, RepoId,
    TaskUlid, WorkerId, WorkerLaunch, WorktreeAssignment, WorktreeBase, WorktreeDisclosure, WorktreePath,
  };

  fn roundtrip(payload: OutboxPayload, key: &IdempotencyKey, repo: &RepoId) {
    let json = encode_payload(&payload).expect("encode");
    assert_eq!(decode_payload(key, repo, &json).expect("decode"), payload, "{json}");
  }

  /// 段 3e-1 より前に書いた起動命令の行（`issues`・`pr_number` なし）も、空の Issue・PR なしとして戻る。
  #[test]
  fn launch_rows_written_before_issues_and_pr_were_added_still_decode() {
    let key = IdempotencyKey::parse("spawn:o/r:01JF0000000000000000000000:1").expect("key");
    let repo = RepoId::parse("o/r").expect("repo");
    let legacy = r#"{"type":"Launch","orca_repo_id":"uuid","worker_id":"w-1","task_ulid":"01JF0000000000000000000000","epoch":1,"resume":false,"model":"gemini-4-neon-medium","worktree":{"kind":"ChildFromDefaultBranch"},"record_start":false}"#;
    let OutboxPayload::Launch(order) = decode_payload(&key, &repo, legacy).expect("legacy row") else {
      panic!("launch")
    };
    assert!(order.launch.issues.is_empty());
    assert_eq!(order.launch.pr, None);
  }

  #[test]
  fn every_payload_shape_roundtrips_through_json() {
    let repo = RepoId::parse("acme/alpha").expect("repo");
    let key = IdempotencyKey::parse("k:1").expect("key");
    let task = TaskUlid::from_key(TaskKey::new(1, 2));
    let epoch = FencingEpoch::new(7).expect("epoch");
    let worker = WorkerId::parse("w-1").expect("worker");
    let bases = [
      WorktreeBase::Pr(PrNumber::new(9).expect("pr")),
      WorktreeBase::PushedBranch("ws-01234567".to_string()),
      WorktreeBase::DefaultBranch,
    ];
    let mut worktrees: Vec<WorktreeAssignment> = bases
      .into_iter()
      .map(|base| {
        WorktreeAssignment::NewChild(ChildWorktreePlan { repo: repo.clone(), base, task: task.clone(), epoch })
      })
      .collect();
    worktrees.push(WorktreeAssignment::Existing(WorktreePath::parse(Path::new("/w/c1")).expect("path")));
    let non_utf8 = std::ffi::OsStr::from_bytes(b"/w/c-\xFF");
    worktrees.push(WorktreeAssignment::Existing(WorktreePath::parse(Path::new(non_utf8)).expect("path")));
    for (resume, worktree) in worktrees.into_iter().enumerate() {
      let launch = WorkerLaunch {
        repo: repo.clone(),
        orca_repo_id: "uuid".to_string(),
        worker: worker.clone(),
        task: task.clone(),
        epoch,
        issues: vec![IssueNumber::new(3).expect("issue"), IssueNumber::new(5).expect("issue")],
        pr: (resume % 3 == 0).then(|| PrNumber::new(9).expect("pr")),
        resume: resume % 2 == 0,
        model: ModelName::parse("gemini-4-neon-medium").expect("model"),
        worktree,
        idempotency_key: key.clone(),
      };
      roundtrip(OutboxPayload::Launch(LaunchOrder { agent: None, launch, record_start: resume == 1 }), &key, &repo);
    }
    for dispatch in [None, Some(DispatchId::parse("ctx_1").expect("dispatch"))] {
      let order = InterruptOrder {
        channel: None,
        target_bot: None,
        lookup_run: Some("run_old".into()),
        repo: repo.clone(),
        worker: worker.clone(),
        dispatch,
        task: task.clone(),
        stale_epoch: epoch,
      };
      roundtrip(OutboxPayload::Interrupt(order), &key, &repo);
    }
    let violation = ConfigViolation::new(ConfigErrorCode::ShrinkBelowBusy, FieldPath::root().key("a").index(0), "m");
    let hash = ConfigHash::of_entries(&[("a".to_string(), "b".to_string())]);
    let notices = vec![
      LieutenantNotice::Escalated {
        task: task.clone(),
        reason: EscalationReason::PoisonPill { attempts: AttemptCount::new(3) },
        pr: Some(PrNumber::new(4).expect("pr")),
        unclosed_issues: vec![IssueNumber::new(5).expect("issue")],
        worktree: None,
      },
      LieutenantNotice::Escalated {
        task: task.clone(),
        reason: EscalationReason::RestrictedAction(RestrictedAction::CiWorkflowChangeApproval),
        pr: None,
        unclosed_issues: Vec::new(),
        worktree: None,
      },
      LieutenantNotice::Handover {
        task: task.clone(),
        old_worker: worker.clone(),
        stale_epoch: epoch,
        new_worker: WorkerId::parse("w-2").expect("worker"),
        new_epoch: FencingEpoch::new(8).expect("epoch"),
      },
      LieutenantNotice::reload_failed(Some(hash), hash, &[violation]),
      LieutenantNotice::DeliveryAbandoned {
        abandoned_key: key.clone(),
        task: Some(task.clone()),
        detail: "gone".to_string(),
      },
      LieutenantNotice::SnapshotUnavailable { task, failures: 3, detail: "graphql_not_found:issue".to_string() },
    ];
    for body in notices {
      let message = LieutenantMessage {
        channel: None,
        idempotency_key: key.clone(),
        repo: repo.clone(),
        target_bot: "bot".to_string(),
        body,
      };
      roundtrip(OutboxPayload::Notice(message), &key, &repo);
    }
  }

  /// SC-018：元の作業ツリー（空白・改行・UTF-8 でないバイト）と生成時の経路を保存し、同じ値へ戻す。
  #[test]
  fn escalated_notices_keep_the_disclosed_tree_and_route() {
    let repo = RepoId::parse("acme/alpha").expect("repo");
    let key = IdempotencyKey::parse("notify:acme/alpha:k:1").expect("key");
    let raws: [&[u8]; 3] = [b"/tmp/ws 83", b"/tmp/a\nrepo: evil/x", b"/tmp/ws-\xff"];
    for raw in raws {
      for channel in [EscalationChannel::OrcaMail, EscalationChannel::Stdout] {
        let path = WorktreePath::parse(Path::new(std::ffi::OsStr::from_bytes(raw))).expect("path");
        let body = LieutenantNotice::Escalated {
          task: TaskUlid::from_key(TaskKey::new(1, 2)),
          reason: EscalationReason::UnpushedDiffUnsafe,
          pr: None,
          unclosed_issues: Vec::new(),
          worktree: Some(WorktreeDisclosure { path, channel }),
        };
        let message = LieutenantMessage {
          channel: None,
          idempotency_key: key.clone(),
          repo: repo.clone(),
          target_bot: "worksteal中将".to_string(),
          body,
        };
        roundtrip(OutboxPayload::Notice(message), &key, &repo);
      }
    }
  }

  /// 欄の欠けた行・未知の経路・壊れたパスは「パス不明」と読み替えずに拒否する（未リリースなので旧形式を読まない）。
  #[test]
  fn escalated_rows_without_a_valid_disclosure_field_are_rejected() {
    let repo = RepoId::parse("acme/alpha").expect("repo");
    let key = IdempotencyKey::parse("notify:acme/alpha:k:1").expect("key");
    let head = r#"{"type":"Notice","target_bot":"b","notice":{"kind":"Escalated","task_ulid":"00000000000000000000000001","reason":"UnpushedDiffUnsafe","attempts":0,"pr_number":null,"unclosed_issues":[]"#;
    let explicit_null = format!("{head},\"worktree\":null}}}}");
    assert!(decode_payload(&key, &repo, &explicit_null).is_ok());
    for tail in [
      String::new(),
      r#","worktree":{"path":"/w","channel":"slack"}"#.to_string(),
      r#","worktree":{"path":"relative","channel":"orca-mail"}"#.to_string(),
      r#","worktree":{"path":"bytes:zz","channel":"stdout"}"#.to_string(),
    ] {
      let json = format!("{head}{tail}}}}}");
      assert!(decode_payload(&key, &repo, &json).is_err(), "{json}");
    }
  }

  #[test]
  fn malformed_values_are_reported_as_corruption() {
    let repo = RepoId::parse("acme/alpha").expect("repo");
    let key = IdempotencyKey::parse("k:1").expect("key");
    let bad = r#"{"type":"Interrupt","worker_id":"w","task_ulid":"short","stale_epoch":1,"dispatch_id":null}"#;
    assert!(decode_payload(&key, &repo, bad).is_err());
    let zero = r#"{"type":"Interrupt","worker_id":"w","task_ulid":"00000000000000000000000001","stale_epoch":0,"dispatch_id":null}"#;
    assert!(decode_payload(&key, &repo, zero).is_err());
  }
}
