//! 永続化済みの行（`HydrationInput`）から `CoreGateway` を復元する。
//!
//! `SchedulerState::new`（永続化済みの `next_epoch`）にプールを 1 つずつ `add_pool` するので、復元した状態は
//! 起動時と同じ検査（`DuplicateRepoKey` → `DuplicateWorkerKey` → `StaleEpoch` → `PoolNotWellFormed`）を通る。

use worksteal_domain::{
  GlobalHostBudget, GlobalPriorityQueue, Lease, LocalDeque, RepoPool, RetryTracker, SchedulerState, Task, WorkerSlot,
};

use super::{CoreGateway, HydrateError, well_formed_diagnosis};
use crate::{HydrationInput, KeyInternTable, PoolRecord, SlotRecord, TaskRecord};

impl CoreGateway {
  /// 行データから状態を復元する。`host_budget` は永続化しない揮発値なので、呼び出し側が安全側の値を渡す。
  pub fn hydrate(input: HydrationInput, host_budget: GlobalHostBudget) -> Result<Self, HydrateError> {
    let mut scheduler = SchedulerState::new(host_budget, input.next_epoch);
    scheduler.set_global_paused(input.global_paused);
    let mut interns = KeyInternTable::new();
    for record in input.pools {
      interns.bind_repo(record.repo_id.clone(), record.repo_key).map_err(HydrateError::ConflictingKey)?;
      for slot in &record.slots {
        interns.bind_worker(slot.worker_id.clone(), slot.worker_key).map_err(HydrateError::ConflictingKey)?;
      }
      let repo = record.repo_id.clone();
      let pool = build_pool(record);
      if let Err(error) = scheduler.add_pool(pool.clone()) {
        let diagnostics = well_formed_diagnosis::diagnose(&scheduler, &pool);
        return Err(HydrateError::PoolRejected { repo, error, diagnostics });
      }
    }
    Ok(Self { scheduler, interns, commit_seq: input.commit_seq, binding: input.binding })
  }
}

fn build_pool(record: PoolRecord) -> RepoPool {
  let mut pool = RepoPool::new(record.repo_key, record.max_workers);
  pool.paused = record.paused;
  pool.slots = record.slots.into_iter().map(build_slot).collect();
  pool.global_queue = GlobalPriorityQueue { entries: record.global_queue };
  pool.tasks = record.tasks.into_iter().map(build_task).collect();
  pool
}

fn build_slot(record: SlotRecord) -> WorkerSlot {
  WorkerSlot {
    worker_key: record.worker_key,
    state: record.state,
    current_task: record.current_task,
    local_deque: LocalDeque { entries: record.local_deque },
  }
}

fn build_task(record: TaskRecord) -> Task {
  let active_lease = record.lease.map(|lease| Lease {
    worker_key: lease.worker_key,
    task_key: record.key,
    epoch: lease.epoch,
    effective_activity_at: lease.effective_activity_at,
    grace_deadline: lease.grace_deadline,
  });
  Task {
    key: record.key,
    linked_issues: record.linked_issues,
    parent_issue: record.parent_issue,
    pr_number: record.pr_number,
    blocked_by_issues: record.blocked_by_issues,
    state: record.state,
    priority: record.priority,
    override_priority: record.override_priority,
    excluded_locally: record.excluded_locally,
    excluded_by_label: record.excluded_by_label,
    pr_updated_at: record.pr_updated_at,
    pr_merged_at: record.pr_merged_at,
    unclosed_issue_notified: record.unclosed_issue_notified,
    active_lease,
    retry: RetryTracker { attempts: record.attempts, next_retry_at: record.next_retry_at },
    last_webhook_observed_at: record.last_webhook_observed_at,
    last_github_updated_at: record.last_github_updated_at,
    last_observed_github_state: record.last_observed_github_state,
  }
}
