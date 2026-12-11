//! 割当（`assignTask`・`stealTask`・`dryRunEvaluate`・`pushToLocalDeque`）の写し。
//!
//! - D1：Quint の `stealTask` は Rust の 1 本割当（`ScheduleWorker`＝`schedule_next`、なければ `steal_task`）に写す。
//! - D3：前の担当があるタスクの割当は、作業ツリー検査の結果が来るまで確定しない。ハーネスは前の担当の作業ツリーの
//!   検査結果を `FakeGitWorktree` に置き、1 回目の割当で検査を要求させ（`Parked`）、2 回目で消費させる。
//!   未 push 差分を引き継ぐ場合は、旧ワーカーの終了（旧世代の `Completed` の標本）を先に与える。
//! - D4：MQ 脱落後の `Cooldown` が明けていないタスクの割当は判定不能。
//! - D9・同 tier：Rust が Quint と別のタスクを選んだら、理由を分類して打ち切る（それ以外は射影の比較で不一致になる）。
//! - Quint の `dry_run` は核に写さない。`dry_run` 中の割当は読み取り専用の計画（`PlanSchedule`）に替える。

use worksteal_domain::{DomainEffect, OrcaWorkerStatus, PrNumber, PriorityTier, WorktreePolicy, WorktreeState};
use worksteal_runtime::{
  ControlInput, ControlReply, HeartbeatInput, OrcaStatusSample, PoolControl, RuntimeInput, TaskControl,
  WorktreeActivity, WorktreeInspection, WorktreePath,
};

use crate::action_driver::ActionDriver;
use crate::applied::Applied;
use crate::harness_world::rust_time;
use crate::quint_worktree::QuintWorktree;
use crate::undecidable::Undecidable;

impl ActionDriver<'_> {
  fn schedule(&mut self, worker: u64) -> Result<Vec<ControlReply>, String> {
    let (repo, worker) = self.rust_worker(worker)?;
    self.send(RuntimeInput::Control(ControlInput::Pool(PoolControl::ScheduleWorker { repo, worker })))
  }

  fn plan(&mut self, worker: u64) -> Result<Vec<ControlReply>, String> {
    let (repo, worker) = self.rust_worker(worker)?;
    self.send(RuntimeInput::Control(ControlInput::Pool(PoolControl::PlanSchedule { repo, worker })))
  }

  /// Rust でワーカーが担当しているタスク（Quint のキー）。
  fn rust_current(&self, worker: u64) -> Result<Option<u64>, String> {
    let (repo, id) = self.rust_worker(worker)?;
    let core = self.world.core()?;
    let Some(key) = core.view().interns().worker_key(&id) else { return Ok(None) };
    let slot = self.world.pool(&repo).and_then(|pool| pool.slots.iter().find(|s| s.worker_key == key));
    Ok(slot.and_then(|s| s.current_task).and_then(|task| self.world.keys.quint_task(task)))
  }

  fn tier(&self, key: u64) -> Result<PriorityTier, String> {
    Ok(self.pre.task(key)?.effective_priority())
  }

  fn in_other_deque(&self, worker: u64, key: u64) -> bool {
    self.pre.workers.values().any(|w| w.id != worker && w.local_deque.contains(&key))
  }

  /// Quint が `key` を `worker` に割り当てたのに Rust が別のタスクを選んだときの分類。
  fn classify_choice(&self, worker: u64, key: u64, chosen: Option<u64>) -> Result<Option<Undecidable>, String> {
    let Some(chosen) = chosen.filter(|c| *c != key) else { return Ok(None) };
    if self.tier(chosen)? == self.tier(key)? {
      return Ok(Some(Undecidable::SameTierTieBreak));
    }
    if self.in_other_deque(worker, key) || self.in_other_deque(worker, chosen) {
      return Ok(Some(Undecidable::D9OtherDequeHigherTier));
    }
    Ok(None)
  }

  /// `assignTask`。
  pub fn assign(&mut self, worker: u64, key: u64) -> Result<Applied, String> {
    if self.mirror.dry_run {
      return self.plan(worker).map(Applied::Sent);
    }
    if self.mirror.held.contains(&key) {
      return Ok(Applied::Skipped(Undecidable::D4CooldownPending));
    }
    let replies = self.schedule(worker)?;
    self.after_assignment(worker, key, replies)
  }

  fn after_assignment(&mut self, worker: u64, key: u64, replies: Vec<ControlReply>) -> Result<Applied, String> {
    if self.post.is_some()
      && let Some(reason) = self.classify_choice(worker, key, self.rust_current(worker)?)?
    {
      return Ok(Applied::Skipped(reason));
    }
    Ok(Applied::Sent(replies))
  }

  /// `stealTask`。
  pub fn steal(&mut self, new: u64, key: u64, old: u64) -> Result<Applied, String> {
    if self.post.is_none() && self.pre.task(key)?.last_worker != Some(old) {
      return Ok(Applied::Skipped(Undecidable::OldWorkerNotAnInput));
    }
    if self.mirror.dry_run {
      return self.plan(new).map(Applied::Sent);
    }
    if self.mirror.held.contains(&key) {
      return Ok(Applied::Skipped(Undecidable::D4CooldownPending));
    }
    if let Some(reason) = self.script_inspection(key)? {
      return Ok(Applied::Skipped(reason));
    }
    let mut replies = self.schedule(new)?;
    let assigned = self.rust_current(new)?.is_some();
    let escalated = self.world.task(key).is_some_and(|(_, t)| t.state == worksteal_domain::TaskState::Escalated);
    if !assigned && !escalated {
      replies.extend(self.schedule(new)?);
    }
    self.after_assignment(new, key, replies)
  }

  /// 前の担当の作業ツリーの検査結果を置く。未 push 差分を引き継ぐなら旧ワーカーの終了の標本も与える。
  fn script_inspection(&mut self, key: u64) -> Result<Option<Undecidable>, String> {
    let (repo, ulid) = self.rust_task(key)?;
    let Some(prior) = self.world.prior_dispatch(&repo, &ulid)? else { return Ok(None) };
    let Some(path) = prior.worktree.clone() else { return Ok(None) };
    let (worktree, safe4) = self.mirror.worktrees.get(&key).copied().unwrap_or((QuintWorktree::NoPrClean, true));
    let pr = self.world.task(key).and_then(|(_, t)| t.pr_number);
    let state = match worktree {
      | QuintWorktree::PrExists => WorktreeState::HasExistingPr {
        pr_number: pr.map_or_else(|| PrNumber::new(1).map_err(|e| format!("{e:?}")), Ok)?,
      },
      | QuintWorktree::NoPrPushed => WorktreeState::NoPrWithPushedBranch,
      | QuintWorktree::NoPrUnpushedDiff => WorktreeState::NoPrWithUnpushedLocalDiff,
      | QuintWorktree::NoPrClean => WorktreeState::NoPrClean,
    };
    let inspection = WorktreeInspection {
      state,
      unpushed_safe: safe4,
      inspected_at: rust_time(self.pre.now),
      pushed_branch: Some("mbt/pushed-branch".to_string()),
    };
    self.world.git.set_inspection(WorktreePath::parse(&path).map_err(|e| e.to_string())?, inspection);
    let policy = self.pre.repo(self.pre.task(key)?.repo)?.policy;
    let hands_over_diff =
      worktree == QuintWorktree::NoPrUnpushedDiff && safe4 && policy == WorktreePolicy::HandoverOrEscalate;
    if !hands_over_diff {
      return Ok(None);
    }
    if !self.prior_exit_provable(&prior)? {
      return Ok(Some(Undecidable::PriorExitUnprovable));
    }
    let input = RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo,
      worker: prior.worker,
      status: OrcaStatusSample::Known(OrcaWorkerStatus::Completed),
      activity: WorktreeActivity { has_worktree_process: false, has_heavy_queue_job: false },
    });
    self.send(input)?;
    Ok(None)
  }

  /// 旧ワーカーの標本が旧世代のものになる（旧ワーカーが今リースを持たず、最後の dispatch が旧世代）か。
  fn prior_exit_provable(&self, prior: &crate::harness_world::PriorDispatch) -> Result<bool, String> {
    let core = self.world.core()?;
    let Some(worker_key) = core.view().interns().worker_key(&prior.worker) else { return Ok(false) };
    let leased = core
      .view()
      .scheduler()
      .pools
      .iter()
      .flat_map(|pool| pool.tasks.iter())
      .any(|task| task.active_lease.is_some_and(|lease| lease.worker_key == worker_key));
    Ok(!leased && self.world.last_epoch_of_worker(&prior.worker)? == Some(prior.epoch))
  }

  /// `dryRunEvaluate`。計画の起動命令が `key`（または同じ tier のタスク）でなければ不一致。
  pub fn dry_run_evaluate(&mut self, worker: u64, key: u64) -> Result<Applied, String> {
    let replies = self.plan(worker)?;
    let planned = replies.iter().find_map(|reply| match reply {
      | ControlReply::Planned(effects) => effects.iter().find_map(|effect| match effect {
        | DomainEffect::SpawnWorker { task_key, .. } | DomainEffect::ResumeWorker { task_key, .. } => {
          self.world.keys.quint_task(*task_key)
        },
        | _ => None,
      }),
      | _ => None,
    });
    match planned {
      | Some(chosen) if chosen == key => Ok(Applied::Sent(replies)),
      | Some(chosen) if self.tier(chosen)? == self.tier(key)? => Ok(Applied::Skipped(Undecidable::SameTierTieBreak)),
      | other => Ok(Applied::Mismatch(format!("dry-run planned {other:?}, Quint evaluated task {key}"))),
    }
  }

  /// `pushToLocalDeque`。
  pub fn push_local(&mut self, worker: u64, key: u64) -> Result<Applied, String> {
    if self.post.is_some() && self.tier(key)? == PriorityTier::MergeQueueRecovery {
      return Ok(Applied::Skipped(Undecidable::MqrLocalPush));
    }
    let (repo, task) = self.rust_task(key)?;
    let (_, worker) = self.rust_worker(worker)?;
    self
      .send(RuntimeInput::Control(ControlInput::Task(TaskControl::PushLocal { repo, worker, task })))
      .map(Applied::Sent)
  }
}
