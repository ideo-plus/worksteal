//! ドメインの値と SQLite の列表現の相互変換。

use worksteal_domain::{
  EjectionReason, ObservedGitHubState, PriorityTier, TaskKey, TaskState, TimestampSecs, WorkerSlotState,
};

use super::StoreError;
use crate::TaskUlid;

pub(crate) const fn task_state_text(state: TaskState) -> &'static str {
  match state {
    | TaskState::Blocked => "Blocked",
    | TaskState::Queued => "Queued",
    | TaskState::Assigned => "Assigned",
    | TaskState::InMergeQueue => "InMergeQueue",
    | TaskState::AwaitingIssueClose => "AwaitingIssueClose",
    | TaskState::Cooldown => "Cooldown",
    | TaskState::Completed => "Completed",
    | TaskState::Escalated => "Escalated",
  }
}

pub(crate) fn parse_task_state(text: &str) -> Result<TaskState, StoreError> {
  const ALL: [TaskState; 8] = [
    TaskState::Blocked,
    TaskState::Queued,
    TaskState::Assigned,
    TaskState::InMergeQueue,
    TaskState::AwaitingIssueClose,
    TaskState::Cooldown,
    TaskState::Completed,
    TaskState::Escalated,
  ];
  ALL.into_iter().find(|s| task_state_text(*s) == text).ok_or_else(|| corrupt("tasks.state", text))
}

pub(crate) const fn slot_state_text(state: WorkerSlotState) -> &'static str {
  match state {
    | WorkerSlotState::Idle => "Idle",
    | WorkerSlotState::Busy => "Busy",
    | WorkerSlotState::Draining => "Draining",
    | WorkerSlotState::Faulted => "Faulted",
  }
}

pub(crate) fn parse_slot_state(text: &str) -> Result<WorkerSlotState, StoreError> {
  const ALL: [WorkerSlotState; 4] =
    [WorkerSlotState::Idle, WorkerSlotState::Busy, WorkerSlotState::Draining, WorkerSlotState::Faulted];
  ALL.into_iter().find(|s| slot_state_text(*s) == text).ok_or_else(|| corrupt("worker_slots.state", text))
}

pub(crate) fn parse_priority(rank: i64, column: &'static str) -> Result<PriorityTier, StoreError> {
  const ALL: [PriorityTier; 4] =
    [PriorityTier::MergeQueueRecovery, PriorityTier::StalePrRecovery, PriorityTier::BugFirst, PriorityTier::Normal];
  ALL.into_iter().find(|p| i64::from(p.rank()) == rank).ok_or_else(|| corrupt(column, rank))
}

pub(crate) const fn observed_text(state: ObservedGitHubState) -> &'static str {
  match state {
    | ObservedGitHubState::Open => "Open",
    | ObservedGitHubState::InMergeQueue => "InMergeQueue",
    | ObservedGitHubState::Merged => "Merged",
    | ObservedGitHubState::Ejected(EjectionReason::CiFailed) => "Ejected:CiFailed",
    | ObservedGitHubState::Ejected(EjectionReason::MergeConflict) => "Ejected:MergeConflict",
    | ObservedGitHubState::Ejected(EjectionReason::Timeout) => "Ejected:Timeout",
    | ObservedGitHubState::Ejected(EjectionReason::RemovedByUser) => "Ejected:RemovedByUser",
    | ObservedGitHubState::Ejected(EjectionReason::Unknown) => "Ejected:Unknown",
  }
}

pub(crate) fn parse_observed(text: &str) -> Result<ObservedGitHubState, StoreError> {
  const ALL: [ObservedGitHubState; 8] = [
    ObservedGitHubState::Open,
    ObservedGitHubState::InMergeQueue,
    ObservedGitHubState::Merged,
    ObservedGitHubState::Ejected(EjectionReason::CiFailed),
    ObservedGitHubState::Ejected(EjectionReason::MergeConflict),
    ObservedGitHubState::Ejected(EjectionReason::Timeout),
    ObservedGitHubState::Ejected(EjectionReason::RemovedByUser),
    ObservedGitHubState::Ejected(EjectionReason::Unknown),
  ];
  ALL.into_iter().find(|s| observed_text(*s) == text).ok_or_else(|| corrupt("tasks.last_observed_github_state", text))
}

/// `u64` を `INTEGER` へ。`i64::MAX` を超える値は符号反転させずに拒否する。
pub(crate) fn to_sql_int(value: u64, column: &'static str) -> Result<i64, StoreError> {
  i64::try_from(value).map_err(|_| StoreError::OutOfRange { column })
}

/// `INTEGER` を `u64` へ。負値は破損として拒否する。
pub(crate) fn from_sql_int(value: i64, column: &'static str) -> Result<u64, StoreError> {
  u64::try_from(value).map_err(|_| corrupt(column, value))
}

pub(crate) fn opt_time_to_sql(value: Option<TimestampSecs>, column: &'static str) -> Result<Option<i64>, StoreError> {
  value.map(|t| to_sql_int(t.get(), column)).transpose()
}

pub(crate) fn opt_time_from_sql(value: Option<i64>, column: &'static str) -> Result<Option<TimestampSecs>, StoreError> {
  value.map(|v| from_sql_int(v, column).map(TimestampSecs::new)).transpose()
}

pub(crate) fn task_key_text(key: TaskKey) -> String {
  TaskUlid::from_key(key).as_str().to_string()
}

pub(crate) fn parse_task_key(text: &str, column: &'static str) -> Result<TaskKey, StoreError> {
  TaskUlid::parse(text).map(|ulid| ulid.to_key()).map_err(|_| corrupt(column, text))
}

pub(crate) fn corrupt(column: &'static str, value: impl ToString) -> StoreError {
  StoreError::Corrupt { column, value: value.to_string() }
}
