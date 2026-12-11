//! `add_pool` が拒否したプールについて、どの整合条件が破れているかを列挙する（ドメインの判定は `bool` だけ）。
//!
//! 条件は Lean の `WellFormed`（15 条件）と `add_pool` のプール横断検査に対応する。

use worksteal_domain::{RepoPool, SchedulerState, Task, TaskState, WorkerSlotState};

use crate::TaskUlid;

/// 破れている条件を、関係するキーとともに人が読める文で返す。
pub(super) fn diagnose(scheduler: &SchedulerState, pool: &RepoPool) -> Vec<String> {
  let mut out = Vec::new();
  cross_pool(scheduler, pool, &mut out);
  slot_conditions(pool, &mut out);
  for task in &pool.tasks {
    task_conditions(scheduler, pool, task, &mut out);
  }
  task_pair_conditions(pool, &mut out);
  out
}

fn ulid(task: &Task) -> TaskUlid {
  TaskUlid::from_key(task.key)
}

const fn is_leased(state: WorkerSlotState) -> bool {
  matches!(state, WorkerSlotState::Busy | WorkerSlotState::Draining)
}

fn cross_pool(scheduler: &SchedulerState, pool: &RepoPool, out: &mut Vec<String>) {
  if scheduler.find_pool_index(pool.repo_key).is_some() {
    out.push(format!("repo_key {} is already used by another pool", pool.repo_key.get()));
  }
  for slot in &pool.slots {
    if scheduler.pools.iter().any(|other| other.slots.iter().any(|s| s.worker_key == slot.worker_key)) {
      out.push(format!("worker_key {} is already registered in another pool", slot.worker_key.get()));
    }
  }
}

fn slot_conditions(pool: &RepoPool, out: &mut Vec<String>) {
  if pool.slots.len() > pool.max_workers.as_usize() {
    out.push(format!("{} slots exceed max_workers {}", pool.slots.len(), pool.max_workers.get()));
  }
  for (i, slot) in pool.slots.iter().enumerate() {
    let key = slot.worker_key.get();
    if pool.slots[i + 1..].iter().any(|other| other.worker_key == slot.worker_key) {
      out.push(format!("worker_key {key} appears in more than one slot"));
    }
    if is_leased(slot.state) && slot.current_task.is_none() {
      out.push(format!("worker {key} is {:?} without a current task", slot.state));
    }
    let Some(current) = slot.current_task else { continue };
    let leased_here = pool
      .tasks
      .iter()
      .any(|t| t.key == current && t.active_lease.is_some_and(|lease| lease.worker_key == slot.worker_key));
    if !is_leased(slot.state) || !leased_here {
      out.push(format!(
        "worker {key} points at task {} without a matching lease (slot state {:?})",
        TaskUlid::from_key(current),
        slot.state
      ));
    }
  }
}

fn task_conditions(scheduler: &SchedulerState, pool: &RepoPool, task: &Task, out: &mut Vec<String>) {
  let id = ulid(task);
  if (task.state == TaskState::Assigned) != task.active_lease.is_some() {
    out.push(format!("task {id} is {:?} but lease presence is {}", task.state, task.active_lease.is_some()));
  }
  if task.state == TaskState::Assigned && !task.blocked_by_issues.is_empty() {
    out.push(format!("task {id} is Assigned with unresolved blockers"));
  }
  if !task.linked_issues.windows(2).all(|w| w[0] < w[1]) {
    out.push(format!("task {id} linked_issues are not strictly ascending"));
  }
  if !task.blocked_by_issues.windows(2).all(|w| w[0] < w[1]) {
    out.push(format!("task {id} blocked_by_issues are not strictly ascending"));
  }
  if task.linked_issues.iter().any(|issue| task.blocked_by_issues.contains(issue)) {
    out.push(format!("task {id} is blocked by one of its own linked issues"));
  }
  let Some(lease) = task.active_lease else { return };
  if lease.task_key != task.key {
    out.push(format!("task {id} holds a lease for task {}", TaskUlid::from_key(lease.task_key)));
  }
  if lease.epoch >= scheduler.next_epoch {
    out.push(format!(
      "task {id} lease epoch {} is not below next_epoch {}",
      lease.epoch.get(),
      scheduler.next_epoch.get()
    ));
  }
  let slot_ok = pool
    .slots
    .iter()
    .any(|slot| slot.worker_key == lease.worker_key && is_leased(slot.state) && slot.current_task == Some(task.key));
  if !slot_ok {
    out.push(format!("task {id} lease points at worker {} whose slot does not hold it", lease.worker_key.get()));
  }
}

fn task_pair_conditions(pool: &RepoPool, out: &mut Vec<String>) {
  for (i, a) in pool.tasks.iter().enumerate() {
    for b in &pool.tasks[i + 1..] {
      pair_conditions(a, b, out);
    }
  }
}

fn pair_conditions(a: &Task, b: &Task, out: &mut Vec<String>) {
  let (ida, idb) = (ulid(a), ulid(b));
  if a.key == b.key {
    out.push(format!("task {ida} appears more than once"));
  }
  if let (Some(la), Some(lb)) = (a.active_lease, b.active_lease)
    && la.epoch == lb.epoch
  {
    out.push(format!("tasks {ida} and {idb} share lease epoch {}", la.epoch.get()));
  }
  if !(a.is_active() && b.is_active()) {
    return;
  }
  if a.linked_issues.iter().any(|issue| b.linked_issues.contains(issue)) {
    out.push(format!("active tasks {ida} and {idb} share a linked issue"));
  }
  if a.pr_number.is_some() && a.pr_number == b.pr_number {
    out.push(format!("active tasks {ida} and {idb} share a PR"));
  }
}
