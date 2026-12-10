//! `worksteal` の純粋関数型ドメイン層（Functional Core）。
//!
//! 本クレートは `#![no_std]`（`extern crate alloc` のみ）・`#![forbid(unsafe_code)]` で構築し、
//! 文字列型・浮動小数点・同期プリミティブ・`Iterator` コンビネータを排除することで
//! Charon / Aeneas による Lean 4 抽出と定理証明に適合させる。

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

extern crate alloc;

mod attempt_count;
mod authority_decision;
mod composite_heartbeat_signal;
mod decision;
mod domain_effect;
mod domain_error;
mod domain_event;
mod duration_secs;
mod ejection_reason;
mod escalation_reason;
mod external_escalation_cause;
mod fencing;
mod fencing_epoch;
mod github_observation;
mod global_host_budget;
mod global_priority_queue;
mod heartbeat_policy;
mod issue_number;
mod issue_set;
mod lease;
mod local_deque;
mod max_workers;
mod merge_queue;
mod observation_source;
mod observed_github_state;
mod orca_worker_status;
mod permille;
mod pool_queries;
mod pr_number;
mod priority_tier;
mod repo_key;
mod repo_pool;
mod requested_action;
mod restricted_action;
mod retry_limit;
mod retry_policy;
mod retry_tracker;
mod scheduler_state;
mod scheduling;
mod slot_limit;
mod task;
mod task_key;
mod task_ops;
mod task_state;
mod timestamp_secs;
mod transition_outcome;
mod well_formedness;
mod worker_key;
mod worker_slot;
mod worker_slot_state;
mod worktree_handover_decision;
mod worktree_policy;
mod worktree_state;

pub use attempt_count::AttemptCount;
pub use authority_decision::AuthorityDecision;
pub use composite_heartbeat_signal::CompositeHeartbeatSignal;
pub use decision::{
  apply_max_workers_reload, check_action_authority, check_restricted_action, decide_worktree_handover,
  validate_max_workers_reload,
};
pub use domain_effect::DomainEffect;
pub use domain_error::DomainError;
pub use domain_event::DomainEvent;
pub use duration_secs::DurationSecs;
pub use ejection_reason::EjectionReason;
pub use escalation_reason::EscalationReason;
pub use external_escalation_cause::ExternalEscalationCause;
pub use fencing::{verify_fencing, verify_fencing_and_complete, verify_fencing_and_update_status};
pub use fencing_epoch::FencingEpoch;
pub use github_observation::GitHubObservation;
pub use global_host_budget::GlobalHostBudget;
pub use global_priority_queue::GlobalPriorityQueue;
pub use heartbeat_policy::HeartbeatPolicy;
pub use issue_number::IssueNumber;
pub use issue_set::{
  all_issues_closed, collect_unclosed_issues, contains_issue, filter_internal_blockers, has_common_issue,
  normalize_issue_list,
};
pub use lease::Lease;
pub use local_deque::LocalDeque;
pub use max_workers::MaxWorkers;
pub use merge_queue::{
  apply_github_observation, on_merge_queue_ejected, on_merge_queue_entered, on_merge_queue_merged,
};
pub use observation_source::ObservationSource;
pub use observed_github_state::ObservedGitHubState;
pub use orca_worker_status::OrcaWorkerStatus;
pub use permille::Permille;
pub use pr_number::PrNumber;
pub use priority_tier::PriorityTier;
pub use repo_key::RepoKey;
pub use repo_pool::RepoPool;
pub use requested_action::RequestedAction;
pub use restricted_action::RestrictedAction;
pub use retry_limit::RetryLimit;
pub use retry_policy::RetryPolicy;
pub use retry_tracker::RetryTracker;
pub use scheduler_state::SchedulerState;
pub use scheduling::{evaluate_heartbeat, schedule_and_steal, schedule_next, steal_task};
pub use slot_limit::SlotLimit;
pub use task::Task;
pub use task_key::TaskKey;
pub use task_ops::{
  complete_awaiting_task_manually, complete_escalated_task, enqueue_task, escalate_task, exclude_task, link_pr_to_task,
  pause_repo, promote_stale_prs, recover_escalated_task, reprioritize_task, resume_repo, set_pool_paused,
  tick_cooldown, unexclude_task, verify_merged_issue_closures,
};
pub use task_state::TaskState;
pub use timestamp_secs::TimestampSecs;
pub use transition_outcome::TransitionOutcome;
pub use well_formedness::is_well_formed;
pub use worker_key::WorkerKey;
pub use worker_slot::WorkerSlot;
pub use worker_slot_state::WorkerSlotState;
pub use worktree_handover_decision::WorktreeHandoverDecision;
pub use worktree_policy::WorktreePolicy;
pub use worktree_state::WorktreeState;
