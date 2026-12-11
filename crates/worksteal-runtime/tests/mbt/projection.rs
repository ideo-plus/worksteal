//! 比べる状態の射影（Quint 側と Rust 側を同じ形にする）。
//!
//! 意図的に比べないもの：`ghost`、`now`、`last_obs_seq`・`last_webhook_observed_at`・`processed_webhook_ids`
//! （Rust は `delivery_id_hash` と `last_github_updated_at` で同じ役割を持つ）、
//! `base_priority`・`override_priority` の個別値（実効優先度で比べる）、`last_worker`・`last_epoch`・
//! `last_worktree_action`・`worktree_state`・`unpushed_safe_4conds`（Shell の dispatch と作業ツリーの事実）、
//! `pr_opened_at`・`merged_at`・`issue_close_warned`（計数と通知で比べる）、`host_res`（割当の可否だけ比べる）、`dry_run`。

use std::collections::{BTreeMap, BTreeSet};

use worksteal_domain::{PriorityTier, Task, TaskState, WorkerSlotState, WorktreePolicy};
use worksteal_runtime::RepoId;

use crate::harness_world::{BASE_SECS, HarnessWorld};
use crate::key_map::{KeyMap, REPO_NAMES};
use crate::quint_state::QuintState;
use crate::quint_task::QuintTask;

/// 1 タスクの射影。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectedTask {
  repo: u64,
  state: TaskState,
  /// D8：Quint で回復 tier を持ったことのあるタスクの回復 tier が消えた後も、Rust の `priority` が回復 tier のままなら
  /// `None`（比べない）。
  priority: Option<PriorityTier>,
  excluded_locally: bool,
  excluded_by_label: bool,
  attempts: u64,
  /// リースの（ワーカー, 世代, 実効活動時刻［Quint の時刻］）。
  lease: Option<(u64, u64, i128)>,
  idle_observed: bool,
  pr: Option<u64>,
  linked: Vec<u64>,
  /// `Escalated` のときだけ理由（`PoisonPill`・`RestrictedAction`・`UnpushedDiffUnsafe`）。
  escalated_reason: Option<String>,
  /// `Cooldown` のときだけ期限（Quint の時刻）。D4 保留中は `None`。
  cooldown_until: Option<i128>,
}

/// 1 ワーカーの射影。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectedWorker {
  status: WorkerSlotState,
  current_task: Option<u64>,
  local_deque: Vec<u64>,
}

/// 1 リポジトリの射影。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProjectedRepo {
  paused: bool,
  max_workers: u64,
  /// プールの実際のスロット数（Quint は `max_workers` 本あるものとする）。Quint の ID を持たないスロットは
  /// ワーカーの比較から外すので、再読込の拡大・縮小でスロットが増減したことはこの数で比べる。
  slots: u64,
  policy: WorktreePolicy,
}

/// 比べる状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedState {
  tasks: BTreeMap<u64, ProjectedTask>,
  workers: BTreeMap<u64, ProjectedWorker>,
  repos: BTreeMap<u64, ProjectedRepo>,
  global_paused: bool,
  /// Quint の `next_epoch`（最後に発行した世代）。Rust は `next_epoch - 1`。
  issued_epoch_max: u64,
  host_allows_dispatch: bool,
}

/// D4 保留中のタスク（Quint の `Queued` を Rust の `Cooldown` と対応させる）。
pub type HeldTasks = BTreeSet<u64>;

/// D8 で実効優先度を比べないタスク。
pub type D8Tasks = BTreeSet<u64>;

impl ProjectedState {
  /// Quint の状態から。
  /// `detached` は再読込の縮小で Rust がスロットを捨てた Quint のワーカー（比べない）。
  pub fn from_quint(state: &QuintState, d8: &D8Tasks, detached: &BTreeSet<u64>) -> Self {
    let tasks = state.tasks.values().map(|t| (t.key, quint_task(t, d8.contains(&t.key)))).collect();
    let workers = state
      .workers
      .values()
      .filter(|w| !detached.contains(&w.id))
      .map(|w| {
        (w.id, ProjectedWorker { status: w.status, current_task: w.current_task, local_deque: w.local_deque.clone() })
      })
      .collect();
    let repos = state
      .repos
      .iter()
      .map(|(id, r)| {
        (*id, ProjectedRepo { paused: r.paused, max_workers: r.max_workers, slots: r.max_workers, policy: r.policy })
      })
      .collect();
    Self {
      tasks,
      workers,
      repos,
      global_paused: state.global_paused,
      issued_epoch_max: state.next_epoch,
      host_allows_dispatch: state.host_within_limits(),
    }
  }

  /// Rust の状態から。
  pub fn from_rust(world: &HarnessWorld, d8: &D8Tasks, held: &HeldTasks) -> Result<Self, String> {
    let core = world.core()?;
    let view = core.view();
    let mut tasks = BTreeMap::new();
    let mut workers = BTreeMap::new();
    let mut repos = BTreeMap::new();
    for (index, name) in REPO_NAMES.iter().enumerate() {
      let quint_repo = u64::try_from(index + 1).map_err(|e| e.to_string())?;
      let repo = RepoId::parse(name).map_err(|e| e.to_string())?;
      let pool = world.pool(&repo).ok_or_else(|| format!("pool {name} is missing"))?;
      let settings = view.config().repositories().iter().find(|s| s.repo == *name).ok_or("repo settings")?;
      repos.insert(
        quint_repo,
        ProjectedRepo {
          paused: pool.paused,
          max_workers: u64::from(pool.max_workers.get()),
          slots: u64::try_from(pool.slots.len()).map_err(|e| e.to_string())?,
          policy: settings.worktree.unpushed_diff_policy,
        },
      );
      for task in &pool.tasks {
        let key = world.keys.quint_task(task.key).ok_or_else(|| format!("unmapped Rust task {:?}", task.key))?;
        tasks.insert(key, rust_task(world, quint_repo, task, d8.contains(&key), held.contains(&key))?);
      }
      for slot in &pool.slots {
        let Some(id) = view.interns().worker_id(slot.worker_key) else { continue };
        let Some(quint_worker) = world.keys.quint_worker(id) else { continue };
        workers.insert(quint_worker, rust_worker(&world.keys, slot)?);
      }
    }
    let scheduler = view.scheduler();
    Ok(Self {
      tasks,
      workers,
      repos,
      global_paused: scheduler.global_paused,
      issued_epoch_max: scheduler.next_epoch.get().saturating_sub(1),
      host_allows_dispatch: scheduler.host_budget.allows_dispatch(),
    })
  }

  /// 差分の説明（一致なら `None`）。
  pub fn diff(&self, rust: &Self) -> Option<String> {
    let mut out = Vec::new();
    diff_maps("task", &self.tasks, &rust.tasks, &mut out);
    diff_maps("worker", &self.workers, &rust.workers, &mut out);
    diff_maps("repo", &self.repos, &rust.repos, &mut out);
    if self.global_paused != rust.global_paused {
      out.push(format!("global_paused: quint {} rust {}", self.global_paused, rust.global_paused));
    }
    if self.issued_epoch_max != rust.issued_epoch_max {
      out.push(format!("issued epoch: quint {} rust {}", self.issued_epoch_max, rust.issued_epoch_max));
    }
    if self.host_allows_dispatch != rust.host_allows_dispatch {
      out.push(format!("host allows dispatch: quint {} rust {}", self.host_allows_dispatch, rust.host_allows_dispatch));
    }
    if out.is_empty() { None } else { Some(out.join("; ")) }
  }
}

fn diff_maps<V: PartialEq + std::fmt::Debug>(
  what: &str,
  quint: &BTreeMap<u64, V>,
  rust: &BTreeMap<u64, V>,
  out: &mut Vec<String>,
) {
  let keys: BTreeSet<&u64> = quint.keys().chain(rust.keys()).collect();
  for key in keys {
    let (q, r) = (quint.get(key), rust.get(key));
    if q != r {
      out.push(format!("{what} {key}: quint {q:?} rust {r:?}"));
    }
  }
}

fn quint_task(task: &QuintTask, d8: bool) -> ProjectedTask {
  ProjectedTask {
    repo: task.repo,
    state: task.state,
    priority: if d8 { None } else { Some(task.effective_priority()) },
    excluded_locally: task.excluded_locally,
    excluded_by_label: task.excluded_by_label,
    attempts: task.attempts,
    lease: task.active_lease.map(|l| (l.worker, l.epoch, l.effective_activity_at)),
    idle_observed: task.active_lease.is_some_and(|l| l.idle_observed_at.is_some()),
    pr: task.pr_number,
    linked: task.linked_issues.clone(),
    escalated_reason: (task.state == TaskState::Escalated).then(|| quint_reason(&task.escalated_reason)),
    cooldown_until: (task.state == TaskState::Cooldown).then_some(task.cooldown_until),
  }
}

fn quint_reason(tag: &str) -> String {
  tag.strip_prefix("Esc").unwrap_or(tag).to_string()
}

/// Rust のタスクの `priority` が回復 tier（`MergeQueueRecovery`・`StalePrRecovery`）か。
pub fn keeps_recovery_tier(task: &Task) -> bool {
  matches!(task.priority, PriorityTier::MergeQueueRecovery | PriorityTier::StalePrRecovery)
}

fn rust_task(world: &HarnessWorld, repo: u64, task: &Task, d8: bool, held: bool) -> Result<ProjectedTask, String> {
  let d4 = held && task.state == TaskState::Cooldown;
  let lease = match task.active_lease {
    | Some(lease) => {
      let id = world.core()?.view().interns().worker_id(lease.worker_key).ok_or("lease worker")?.clone();
      let activity = i128::from(lease.effective_activity_at.get()) - i128::from(BASE_SECS);
      Some((world.keys.quint_worker(&id).ok_or("unmapped lease worker")?, lease.epoch.get(), activity))
    },
    | None => None,
  };
  let escalated_reason = if task.state == TaskState::Escalated {
    let ulid = worksteal_runtime::TaskUlid::from_key(task.key);
    let code = world.last_escalation_reason(&ulid)?.unwrap_or_else(|| "missing".to_string());
    Some(code.split(':').next().unwrap_or_default().to_string())
  } else {
    None
  };
  let cooldown_until = if task.state == TaskState::Cooldown && !d4 {
    task.retry.next_retry_at.map(|at| i128::from(at.get()) - i128::from(BASE_SECS))
  } else {
    None
  };
  Ok(ProjectedTask {
    repo,
    state: if d4 { TaskState::Queued } else { task.state },
    priority: if d8 { None } else { Some(task.effective_priority()) },
    excluded_locally: task.excluded_locally,
    excluded_by_label: task.excluded_by_label,
    attempts: u64::from(task.retry.attempts.get()),
    lease,
    idle_observed: task.active_lease.is_some_and(|l| l.grace_deadline.is_some()),
    pr: task.pr_number.map(|pr| pr.get()),
    linked: task.linked_issues.iter().map(|i| i.get()).collect(),
    escalated_reason,
    cooldown_until,
  })
}

fn rust_worker(keys: &KeyMap, slot: &worksteal_domain::WorkerSlot) -> Result<ProjectedWorker, String> {
  let map = |key| keys.quint_task(key).ok_or_else(|| format!("unmapped task in a slot {key:?}"));
  let mut local_deque = slot.local_deque.entries.iter().map(|k| map(*k)).collect::<Result<Vec<_>, _>>()?;
  local_deque.sort_unstable();
  Ok(ProjectedWorker {
    status: if slot.state == WorkerSlotState::Draining { WorkerSlotState::Busy } else { slot.state },
    current_task: slot.current_task.map(map).transpose()?,
    local_deque,
  })
}
