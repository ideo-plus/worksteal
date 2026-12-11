//! Quint の列挙子名（ITF のタグ・ステップ表の字句）をドメインの型へ写す。

use worksteal_domain::{OrcaWorkerStatus, PriorityTier, RestrictedAction, TaskState, WorkerSlotState, WorktreePolicy};

/// Quint の列挙子名の解釈。未知の名前はエラー。
pub struct QuintTags;

impl QuintTags {
  /// `TaskState`。
  pub fn task_state(tag: &str) -> Result<TaskState, String> {
    Ok(match tag {
      | "Blocked" => TaskState::Blocked,
      | "Queued" => TaskState::Queued,
      | "Assigned" => TaskState::Assigned,
      | "Cooldown" => TaskState::Cooldown,
      | "InMergeQueue" => TaskState::InMergeQueue,
      | "AwaitingIssueClose" => TaskState::AwaitingIssueClose,
      | "Completed" => TaskState::Completed,
      | "Escalated" => TaskState::Escalated,
      | other => return Err(format!("unknown TaskState {other}")),
    })
  }

  /// `PriorityTier`。
  pub fn priority(tag: &str) -> Result<PriorityTier, String> {
    Ok(match tag {
      | "Normal" => PriorityTier::Normal,
      | "BugFirst" => PriorityTier::BugFirst,
      | "StalePrRecovery" => PriorityTier::StalePrRecovery,
      | "MergeQueueRecovery" => PriorityTier::MergeQueueRecovery,
      | other => return Err(format!("unknown PriorityTier {other}")),
    })
  }

  /// `WorkerStatus`。
  pub fn worker_status(tag: &str) -> Result<WorkerSlotState, String> {
    Ok(match tag {
      | "WorkerIdle" => WorkerSlotState::Idle,
      | "WorkerBusy" => WorkerSlotState::Busy,
      | "WorkerFaulted" => WorkerSlotState::Faulted,
      | other => return Err(format!("unknown WorkerStatus {other}")),
    })
  }

  /// `UnpushedDiffPolicy`。
  pub fn policy(tag: &str) -> Result<WorktreePolicy, String> {
    Ok(match tag {
      | "HandoverOrEscalate" => WorktreePolicy::HandoverOrEscalate,
      | "EscalateOnly" => WorktreePolicy::EscalateOnly,
      | other => return Err(format!("unknown UnpushedDiffPolicy {other}")),
    })
  }

  /// `RestrictedAction`。
  pub fn restricted(tag: &str) -> Result<RestrictedAction, String> {
    Ok(match tag {
      | "ForcePush" => RestrictedAction::ForcePush,
      | "BranchProtectionChange" => RestrictedAction::BranchProtectionChange,
      | "DesignApproval" => RestrictedAction::DesignApproval,
      | "CiWorkflowChangeApproval" => RestrictedAction::CiWorkflowChangeApproval,
      | "ExternalRepoOperation" => RestrictedAction::ExternalRepoOperation,
      | other => return Err(format!("unknown RestrictedAction {other}")),
    })
  }

  /// `OrcaSignal` の fast-fail 3 種を Orca の状態へ（429 は Orca 上で `QuotaPaused` として見える）。
  pub fn fast_fail_signal(tag: &str) -> Result<OrcaWorkerStatus, String> {
    Ok(match tag {
      | "OrcaHttp429" | "OrcaQuotaPaused" => OrcaWorkerStatus::QuotaPaused,
      | "OrcaErrored" => OrcaWorkerStatus::Errored,
      | other => return Err(format!("unknown fast-fail OrcaSignal {other}")),
    })
  }
}
