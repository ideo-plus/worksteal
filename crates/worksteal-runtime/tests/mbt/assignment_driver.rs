//! 割当（`assignTask`・`stealTask`・`dryRunEvaluate`・`pushToLocalDeque`）の写し。
//!
//! - D1：Quint の `stealTask` は Rust の 1 本割当（`ScheduleWorker`＝`schedule_next`、なければ `steal_task`）に写す。
//! - D3：前の担当があるタスクの割当は、作業ツリー検査の結果が来るまで確定しない。ハーネスは前の担当の作業ツリーの
//!   検査結果を `FakeGitWorktree` に置き、1 回目の割当で検査を要求させ（`Parked`）、2 回目で消費させる。
//!   未 push 差分を引き継ぐ場合は、旧ワーカーの終了（旧世代の `Completed` の標本）を先に与える。
//! - D4：MQ 脱落後の `Cooldown` が明けていないタスクの割当は判定不能。
//! - D9・同 tier：Rust が Quint と別のタスクを選んだら、理由を分類して打ち切る（それ以外は射影の比較で不一致になる）。
//!   Rust の選んだタスクがワーカーのリポジトリで実行できない（Quint の `eligibleTasksForRepo` にない）なら分類しない。
//! - 別リポジトリのタスクの `.fail()` の割当は、`ScheduleWorker` がワーカーのリポジトリのタスクしか選ばないので、
//!   タスクのリポジトリへ当のワーカーの割当を送り、Rust が拒否することで境界を確かめる。
//! - Quint の `dry_run` は核に写さない。`dry_run` 中の割当は読み取り専用の計画（`PlanSchedule`）に替える。

use worksteal_domain::{DomainEffect, OrcaWorkerStatus, PrNumber, PriorityTier, WorktreePolicy, WorktreeState};
use worksteal_runtime::{
  ControlInput, ControlReply, HeartbeatInput, OrcaStatusSample, PoolControl, RuntimeInput, TaskControl,
  WorktreeActivity, WorktreeInspection, WorktreePath,
};

use crate::action_driver::ActionDriver;
use crate::applied::Applied;
use crate::harness_world::rust_time;
use crate::quint_state::QuintState;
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

  fn classify_choice(&self, worker: u64, key: u64, chosen: Option<u64>) -> Result<Option<Undecidable>, String> {
    match chosen.filter(|c| *c != key) {
      | Some(chosen) => classify_choice(self.pre, worker, key, chosen),
      | None => Ok(None),
    }
  }

  /// `assignTask`。
  pub fn assign(&mut self, worker: u64, key: u64) -> Result<Applied, String> {
    if self.mirror.dry_run {
      return self.plan(worker).map(Applied::Sent);
    }
    if self.mirror.held.contains(&key) {
      return Ok(Applied::Skipped(Undecidable::D4CooldownPending));
    }
    let task_repo = self.pre.task(key)?.repo;
    if self.post.is_none() && task_repo != self.pre.worker(worker)?.repo {
      let (_, id) = self.rust_worker(worker)?;
      let repo = crate::key_map::KeyMap::repo(task_repo)?;
      let input = RuntimeInput::Control(ControlInput::Pool(PoolControl::ScheduleWorker { repo, worker: id }));
      return self.send(input).map(Applied::Sent);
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
    if self.post.is_none() && self.pre.task(key)?.last_worker != Some(old) && self.only_old_worker_fails(new, key)? {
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

  /// `.fail()` の `stealTask` で、旧担当の不一致のほかに Quint の前提（全体・リポジトリの一時停止、`dry_run`、ホスト資源、
  /// ワーカーが空き、同じリポジトリ、前の担当がある）がすべて満たされ、Rust の読み取り専用の計画も `new` に `key` を
  /// 割り当てる（＝優先順の選択と同時実行数の上限も満たす）か。満たさなければ別の理由の失敗なので、入力を送って
  /// Rust も割り当てないことを確かめる。
  fn only_old_worker_fails(&mut self, new: u64, key: u64) -> Result<bool, String> {
    let (worker, task) = (self.pre.worker(new)?, self.pre.task(key)?);
    let repo = self.pre.repo(worker.repo)?;
    let quint_ok = !self.pre.global_paused
      && !repo.paused
      && !self.pre.dry_run
      && self.pre.host_within_limits()
      && worker.status == worksteal_domain::WorkerSlotState::Idle
      && task.repo == worker.repo
      && task.last_epoch > 0;
    if !quint_ok {
      return Ok(false);
    }
    Ok(self.planned_task(new)? == Some(key))
  }

  /// 読み取り専用の計画（`PlanSchedule`）が起動するタスク。
  fn planned_task(&mut self, worker: u64) -> Result<Option<u64>, String> {
    let replies = self.plan(worker)?;
    Ok(replies.iter().find_map(|reply| match reply {
      | ControlReply::Planned(effects) => effects.iter().find_map(|effect| match effect {
        | DomainEffect::SpawnWorker { task_key, .. } | DomainEffect::ResumeWorker { task_key, .. } => {
          self.world.keys.quint_task(*task_key)
        },
        | _ => None,
      }),
      | _ => None,
    }))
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
      epoch: worksteal_domain::FencingEpoch::new(prior.epoch).map_err(|e| format!("{e:?}"))?,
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

  /// `dryRunEvaluate`。計画の起動命令が `key` でなければ、割当と同じ分類で判定不能か不一致にする。
  pub fn dry_run_evaluate(&mut self, worker: u64, key: u64) -> Result<Applied, String> {
    let planned = self.planned_task(worker)?;
    match planned {
      | Some(chosen) if chosen == key => Ok(Applied::Sent(Vec::new())),
      | Some(chosen) => Ok(match classify_choice(self.pre, worker, key, chosen)? {
        | Some(reason) => Applied::Skipped(reason),
        | None => Applied::Mismatch(format!("dry-run planned task {chosen}, Quint evaluated task {key}")),
      }),
      | None => Ok(Applied::Mismatch(format!("dry-run planned nothing, Quint evaluated task {key}"))),
    }
  }

  /// `pushToLocalDeque`。
  pub fn push_local(&mut self, worker: u64, key: u64) -> Result<Applied, String> {
    if self.post.is_some() && self.pre.task(key)?.effective_priority() == PriorityTier::MergeQueueRecovery {
      return Ok(Applied::Skipped(Undecidable::MqrLocalPush));
    }
    let (repo, task) = self.rust_task(key)?;
    let (_, worker) = self.rust_worker(worker)?;
    self
      .send(RuntimeInput::Control(ControlInput::Task(TaskControl::PushLocal { repo, worker, task })))
      .map(Applied::Sent)
  }
}

/// Quint の `isSelectedByPriority` の選択の区分（MQR、ワーカー自身の local deque、それ以外の全体の優先順）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectionLayer {
  MergeQueueRecovery,
  OwnLocalDeque,
  GlobalPriority,
}

fn layer(pre: &QuintState, worker: u64, key: u64) -> Result<SelectionLayer, String> {
  Ok(if pre.task(key)?.effective_priority() == PriorityTier::MergeQueueRecovery {
    SelectionLayer::MergeQueueRecovery
  } else if pre.worker(worker)?.local_deque.contains(&key) {
    SelectionLayer::OwnLocalDeque
  } else {
    SelectionLayer::GlobalPriority
  })
}

/// Quint の `eligibleTasksForRepo`：`key` がワーカーのリポジトリの実行できるタスク（`Queued`・除外なし・外部の
/// 未解決の依存なし・試行回数が上限未満）か。
fn eligible(pre: &QuintState, worker: u64, key: u64) -> Result<bool, String> {
  let (repo, task) = (pre.worker(worker)?.repo, pre.task(key)?);
  let external_blocker = task
    .linked_issues
    .iter()
    .flat_map(|issue| pre.github.open_blockers_of(*issue))
    .any(|blocker| !task.linked_issues.contains(&blocker));
  Ok(
    task.repo == repo
      && task.state == worksteal_domain::TaskState::Queued
      && !task.excluded_locally
      && !task.excluded_by_label
      && !external_blocker
      && task.attempts < pre.repo(repo)?.max_attempts,
  )
}

/// Quint が `key` を `worker` に選んだのに Rust が `chosen` を選んだときの分類（`None` は不一致）。
///
/// - Rust の `chosen` がワーカーのリポジトリで実行できなければ、どの例外にも当てずに不一致。
/// - 同じ選択区分の同じ tier なら `SameTierTieBreak`（区分の中の順序は仕様にない）。区分が違えば Quint の選択の層を
///   破っているので不一致（例：自分の local deque を無視して全体の同 tier を選んだ）。
/// - D9：`key` が他ワーカーの deque にあり、`chosen` より上の tier（ランクが小さい）なら `D9OtherDequeHigherTier`。
///   逆向き（Rust が全体の上位を差し置いて他の deque から盗んだ）は不一致。
pub fn classify_choice(pre: &QuintState, worker: u64, key: u64, chosen: u64) -> Result<Option<Undecidable>, String> {
  if !eligible(pre, worker, chosen)? {
    return Ok(None);
  }
  let (key_tier, chosen_tier) = (pre.task(key)?.effective_priority(), pre.task(chosen)?.effective_priority());
  if key_tier == chosen_tier && layer(pre, worker, key)? == layer(pre, worker, chosen)? {
    return Ok(Some(Undecidable::SameTierTieBreak));
  }
  let key_in_other_deque = pre.workers.values().any(|w| w.id != worker && w.local_deque.contains(&key));
  if key_in_other_deque && key_tier.rank() < chosen_tier.rank() {
    return Ok(Some(Undecidable::D9OtherDequeHigherTier));
  }
  Ok(None)
}

#[cfg(test)]
mod tests {
  use worksteal_domain::PriorityTier;

  use super::classify_choice;
  use crate::corpus::Corpus;
  use crate::quint_state::QuintState;
  use crate::undecidable::Undecidable;

  /// `sc001` の投入直後の状態に、リポジトリ 1 のタスク 1〜4（tier は引数）を置き、`own` をワーカー 1、`other` を
  /// ワーカー 2 の local deque に入れる。
  fn state(tiers: [PriorityTier; 4], own: &[u64], other: &[u64]) -> QuintState {
    let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
    let corpus = corpora.iter().find(|c| c.name == "sc001NormalFlowTest").expect("sc001");
    let mut state = corpus.states[1].clone().expect("state after the first enqueue");
    let template = state.tasks.values().next().expect("a task").clone();
    state.tasks.clear();
    for (key, tier) in (1..).zip(tiers) {
      let mut task = template.clone();
      (task.key, task.repo, task.base_priority, task.override_priority, task.recovery_tier) =
        (key, 1, tier, None, None);
      state.tasks.insert(key, task);
    }
    state.workers.get_mut(&1).expect("worker 1").local_deque = own.to_vec();
    state.workers.get_mut(&2).expect("worker 2").local_deque = other.to_vec();
    state
  }

  const N: PriorityTier = PriorityTier::Normal;
  const B: PriorityTier = PriorityTier::BugFirst;

  #[test]
  fn a_same_tier_choice_is_a_tie_only_within_one_selection_layer() {
    let pre = state([N, N, N, N], &[1], &[]);
    assert_eq!(classify_choice(&pre, 1, 2, 3), Ok(Some(Undecidable::SameTierTieBreak)), "both in the global queue");
    assert_eq!(classify_choice(&pre, 1, 1, 2), Ok(None), "Rust ignored the own local deque for a global task");
    assert_eq!(classify_choice(&pre, 1, 2, 1), Ok(None), "Rust took the local deque although Quint chose globally");
  }

  #[test]
  fn d9_covers_only_a_higher_tier_task_in_another_deque() {
    let pre = state([B, N, N, N], &[], &[1]);
    assert_eq!(classify_choice(&pre, 1, 1, 2), Ok(Some(Undecidable::D9OtherDequeHigherTier)));
    let pre = state([N, B, N, N], &[], &[1]);
    assert_eq!(classify_choice(&pre, 1, 2, 1), Ok(None), "Rust stole a lower tier over a higher global task");
    assert_eq!(classify_choice(&pre, 1, 1, 2), Ok(None), "the other-deque task is the lower tier");
  }

  /// REV38-017：Rust が選んだタスクがワーカーのリポジトリで実行できなければ、同 tier・D9 の例外を当てずに不一致にする。
  #[test]
  fn an_ineligible_choice_is_never_excused() {
    let mut pre = state([N, N, N, N], &[], &[]);
    pre.tasks.get_mut(&3).expect("task 3").repo = 2;
    assert_eq!(classify_choice(&pre, 1, 2, 3), Ok(None), "Rust took a task of another repository");
    let mut pre = state([N, N, N, N], &[], &[]);
    pre.tasks.get_mut(&3).expect("task 3").excluded_locally = true;
    assert_eq!(classify_choice(&pre, 1, 2, 3), Ok(None), "Rust took an excluded task");
    let mut pre = state([B, N, N, N], &[], &[1]);
    pre.tasks.get_mut(&2).expect("task 2").state = worksteal_domain::TaskState::Assigned;
    assert_eq!(classify_choice(&pre, 1, 1, 2), Ok(None), "Rust took a task that is not Queued");
  }
}
