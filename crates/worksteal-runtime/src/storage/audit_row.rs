//! `audit_events` 1 行の値。整数キーは外部識別子（`repo_id`・`worker_id`・ULID）へ解決して書く。

use serde_json::{Value, json};
use worksteal_domain::{DomainEvent, EscalationReason, TaskKey, WorkerKey};

use super::column_codec::{observed_text, task_key_text, task_state_text};
use crate::KeyInternTable;
use crate::core_gateway::GatewayAudit;

pub(crate) struct AuditRow {
  pub(crate) event_type: &'static str,
  pub(crate) task: Option<TaskKey>,
  pub(crate) epoch: Option<u64>,
  pub(crate) summary: Value,
}

/// ドメインのイベントの監査上の名前（`audit_events.event_type`）。
pub(crate) fn domain_event_type(event: &DomainEvent) -> &'static str {
  domain_audit(event, &KeyInternTable::default()).event_type
}

/// ドメインのイベントを監査行にする。`event_type` は `Debug` 表現に頼らず明示する。
pub(crate) fn domain_audit(event: &DomainEvent, interns: &KeyInternTable) -> AuditRow {
  let worker = |key: WorkerKey| worker_text(interns, key);
  let (event_type, task, epoch, summary) = match *event {
    | DomainEvent::TaskEnqueued { task_key, initial_state } => {
      ("TaskEnqueued", Some(task_key), None, json!({ "initial_state": task_state_text(initial_state) }))
    },
    | DomainEvent::TaskStateChanged { task_key, from, to } => {
      ("TaskStateChanged", Some(task_key), None, json!({ "from": task_state_text(from), "to": task_state_text(to) }))
    },
    | DomainEvent::TaskAssigned { task_key, worker_key, epoch } => {
      ("TaskAssigned", Some(task_key), Some(epoch.get()), json!({ "worker_id": worker(worker_key) }))
    },
    | DomainEvent::PrLinked { task_key, pr_number } => {
      ("PrLinked", Some(task_key), None, json!({ "pr_number": pr_number.get() }))
    },
    | DomainEvent::MergeQueueEjected { task_key, pr_number, reason, attempts } => (
      "MergeQueueEjected",
      Some(task_key),
      None,
      json!({
        "pr_number": pr_number.get(),
        "reason": observed_text(worksteal_domain::ObservedGitHubState::Ejected(reason)),
        "attempts": attempts.get(),
      }),
    ),
    | DomainEvent::LeaseExtended { task_key, worker_key, effective_activity_at } => (
      "LeaseExtended",
      Some(task_key),
      None,
      json!({ "worker_id": worker(worker_key), "effective_activity_at": effective_activity_at.get() }),
    ),
    | DomainEvent::GraceDeadlineArmed { task_key, worker_key, deadline } => (
      "GraceDeadlineArmed",
      Some(task_key),
      None,
      json!({ "worker_id": worker(worker_key), "deadline": deadline.get() }),
    ),
    | DomainEvent::WorkerFaulted { worker_key, task_key } => {
      ("WorkerFaulted", Some(task_key), None, json!({ "worker_id": worker(worker_key) }))
    },
    | DomainEvent::TaskPriorityUpdated { task_key, priority } => {
      ("TaskPriorityUpdated", Some(task_key), None, json!({ "priority_tier": priority.rank() }))
    },
    | DomainEvent::TaskExclusionChanged { task_key, excluded } => {
      ("TaskExclusionChanged", Some(task_key), None, json!({ "excluded": excluded }))
    },
    | DomainEvent::TaskEscalated { task_key, reason } => {
      ("TaskEscalated", Some(task_key), None, json!({ "reason": reason_code(reason) }))
    },
    | DomainEvent::PoolPauseChanged { paused } => ("PoolPauseChanged", None, None, json!({ "paused": paused })),
    | DomainEvent::ObservationIgnored { task_key } => ("ObservationIgnored", task_key, None, json!({})),
  };
  let mut summary = summary;
  if let (Some(key), Value::Object(map)) = (task, &mut summary) {
    map.insert("task_ulid".to_string(), Value::String(task_key_text(key)));
  }
  AuditRow { event_type, task, epoch, summary }
}

/// ドメインの遷移を伴わないゲートウェイ操作を監査行にする。
pub(crate) fn gateway_audit(audit: &GatewayAudit) -> (Option<&str>, AuditRow) {
  let row = |event_type, summary| AuditRow { event_type, task: None, epoch: None, summary };
  match audit {
    | GatewayAudit::PoolAdded { repo, max_workers } => {
      (Some(repo.as_str()), row("GatewayPoolAdded", json!({ "max_workers": max_workers.get() })))
    },
    | GatewayAudit::PoolRemoved { repo } => (Some(repo.as_str()), row("GatewayPoolRemoved", json!({}))),
    | GatewayAudit::MaxWorkersReloaded { repo, max_workers } => {
      (Some(repo.as_str()), row("GatewayMaxWorkersReloaded", json!({ "max_workers": max_workers.get() })))
    },
    | GatewayAudit::WorkerRegistered { repo, worker } => {
      (Some(repo.as_str()), row("GatewayWorkerRegistered", json!({ "worker_id": worker.as_str() })))
    },
    | GatewayAudit::GlobalPauseChanged { paused } => {
      (None, row("GatewayGlobalPauseChanged", json!({ "paused": paused })))
    },
    | GatewayAudit::HostBudgetChanged { allows_dispatch } => {
      (None, row("GatewayHostBudgetChanged", json!({ "allows_dispatch": allows_dispatch })))
    },
  }
}

/// 外部 ID へ解決する。同じステップでスロットが消えて解決できない場合だけ、キーであることを明示して残す。
fn worker_text(interns: &KeyInternTable, key: WorkerKey) -> String {
  interns.worker_id(key).map_or_else(|| format!("unresolved-worker-key:{}", key.get()), |id| id.as_str().to_string())
}

pub(crate) fn reason_code(reason: EscalationReason) -> String {
  match reason {
    | EscalationReason::PoisonPill { .. } => "PoisonPill".to_string(),
    | EscalationReason::RestrictedAction(action) => format!("RestrictedAction:{action:?}"),
    | EscalationReason::UnpushedDiffUnsafe => "UnpushedDiffUnsafe".to_string(),
    | EscalationReason::UnclosedIssuesAfterMerge => "UnclosedIssuesAfterMerge".to_string(),
  }
}
