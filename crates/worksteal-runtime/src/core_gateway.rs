//! `SchedulerState` を唯一所有し、copy-apply-swap で遷移を確定するゲートウェイ。
//!
//! 外へは `&SchedulerState` だけを渡す。遷移は `prepare`（対象プールを複製して適用）→
//! `SqliteStore::commit`（1 トランザクションで永続化）→ `commit`（成功時だけメモリを差し替え）の順に進める。
//! 永続化に失敗したら `PreparedStep` を捨てるだけでよく、メモリ状態は変わらない。

mod fenced_report;
mod gateway_audit;
mod gateway_command;
mod gateway_error;
mod hydrate;
mod hydrate_error;
mod observation_command;
mod pool_command;
mod pool_dispatch;
mod prepared_step;
mod task_command;
mod tick_command;
mod well_formed_diagnosis;
mod worker_command;

pub use fenced_report::FencedReport;
pub(crate) use gateway_audit::GatewayAudit;
pub use gateway_command::GatewayCommand;
pub use gateway_error::GatewayError;
pub use hydrate_error::HydrateError;
pub use observation_command::ObservationCommand;
pub use pool_command::PoolCommand;
pub use prepared_step::PreparedStep;
pub use task_command::TaskCommand;
pub use tick_command::TickCommand;
pub use worker_command::WorkerCommand;
use worksteal_domain::{
  DomainEffect, FencingEpoch, MaxWorkers, RepoKey, RepoPool, SchedulerState, TimestampSecs, TransitionOutcome,
  WorkerKey, apply_max_workers_reload, pause_repo, resume_repo, set_pool_paused,
};

use crate::{IdError, InternStaging, KeyInternTable, PersistedStep, RepoId, StoreBinding, WorkerId};

/// `SchedulerState` とキー対応表の唯一の所有者。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreGateway {
  scheduler: SchedulerState,
  interns: KeyInternTable,
  commit_seq: u64,
  binding: StoreBinding,
}

impl CoreGateway {
  /// 読み取り専用のスケジューラ状態。
  pub const fn scheduler(&self) -> &SchedulerState {
    &self.scheduler
  }

  /// 読み取り専用のキー対応表。
  pub const fn interns(&self) -> &KeyInternTable {
    &self.interns
  }

  /// 確定済みのステップ数（`scheduler_meta.commit_seq` と一致する）。
  pub const fn commit_seq(&self) -> u64 {
    self.commit_seq
  }

  /// 対象プールを複製して遷移を適用する。`self` は変えない。
  pub fn prepare(&self, command: GatewayCommand, now: TimestampSecs) -> Result<PreparedStep, GatewayError> {
    match command {
      | GatewayCommand::Task { repo, command } => {
        self.prepare_on_pool(&repo, now, |pool, _| pool_dispatch::apply_task(pool, command, &self.interns, now))
      },
      | GatewayCommand::Observation { repo, command } => {
        self.prepare_on_pool(&repo, now, |pool, _| pool_dispatch::apply_observation(pool, command, now))
      },
      | GatewayCommand::Fenced { repo, report } => {
        self.prepare_on_pool(&repo, now, |pool, _| pool_dispatch::apply_fenced(pool, report, now))
      },
      | GatewayCommand::Worker { repo, command } => {
        self.prepare_on_pool(&repo, now, |pool, _| pool_dispatch::apply_worker(pool, command, &self.interns, now))
      },
      | GatewayCommand::Tick { repo, command } => {
        let (budget, paused) = (self.scheduler.host_budget, self.scheduler.global_paused);
        self.prepare_on_pool(&repo, now, |pool, next_epoch| {
          pool_dispatch::apply_tick(pool, command, &self.interns, (&budget, paused), next_epoch, now)
        })
      },
      | GatewayCommand::Pool(command) => self.prepare_pool(command, now),
    }
  }

  /// 永続化済みのステップを確定し、遷移のイベントと効果を返す。`PersistedStep` は `SqliteStore::commit` が
  /// 成功したときだけ作られるので、永続化していないステップでメモリを替えることはできない。別のストアで
  /// 永続化したステップは、`commit_seq` が同じでも `ForeignStep` で拒否する。
  pub fn commit(&mut self, step: PersistedStep) -> Result<TransitionOutcome, GatewayError> {
    let step = step.into_prepared();
    if step.binding != self.binding {
      return Err(GatewayError::ForeignStep);
    }
    if step.base_seq != self.commit_seq {
      return Err(GatewayError::StaleStep { prepared_at: step.base_seq, current: self.commit_seq });
    }
    Ok(self.swap_in(step))
  }

  /// 複数のコマンドを順に適用した 1 つのステップを準備する（全部成功か全部失敗）。`self` は変えない。
  ///
  /// 各コマンドは前のコマンドを適用した後の状態に対して準備する。途中のプールの追加やワーカーの登録で発行した
  /// キーは複製の対応表にだけ仮登録され、`commit` で確定するか、失敗・破棄でまとめて捨てられる。
  /// イベントや効果を出してよいのは 1 プールだけである（`MixedOutcomes`）。
  pub fn prepare_batch(&self, commands: Vec<GatewayCommand>, now: TimestampSecs) -> Result<PreparedStep, GatewayError> {
    let mut scratch = self.clone();
    let mut audits = Vec::new();
    let mut outcome = TransitionOutcome::empty();
    let mut outcome_repo = None;
    for command in commands {
      let step = scratch.prepare(command, now)?;
      audits.extend(step.audits.iter().cloned());
      if !step.outcome.events.is_empty() || !step.outcome.effects.is_empty() {
        if outcome_repo.is_some_and(|repo| Some(repo) != step.outcome_repo) {
          return Err(GatewayError::MixedOutcomes);
        }
        outcome_repo = step.outcome_repo;
        outcome.events.extend(step.outcome.events.iter().cloned());
        outcome.effects.extend(step.outcome.effects.iter().map(DomainEffect::duplicate));
      }
      scratch.swap_in(step);
    }
    let mut step = self.base_step(now);
    step.removed = self
      .scheduler
      .pools
      .iter()
      .filter(|pool| identical(&scratch, &self.interns, pool).is_none())
      .map(|pool| Ok((pool.repo_key, repo_id_of(&self.interns, pool.repo_key)?)))
      .collect::<Result<_, GatewayError>>()?;
    step.pools = scratch
      .scheduler
      .pools
      .iter()
      .filter(|pool| identical(self, &scratch.interns, pool).is_none_or(|current| current != *pool))
      .cloned()
      .collect();
    step.next_epoch = scratch.scheduler.next_epoch;
    step.global_paused = scratch.scheduler.global_paused;
    step.host_budget = scratch.scheduler.host_budget;
    step.interns = scratch.interns;
    step.outcome_repo = outcome_repo;
    step.outcome = outcome;
    step.audits = audits;
    Ok(step)
  }

  /// 1 本割当（`ScheduleOne`）を確定せずに試し、出るはずの効果を返す（`PlanSchedule` と dry-run の問い合わせ）。
  pub fn plan_schedule(
    &self,
    repo: &RepoId,
    worker: &WorkerId,
    now: TimestampSecs,
  ) -> Result<Vec<DomainEffect>, GatewayError> {
    let command =
      GatewayCommand::Tick { repo: repo.clone(), command: TickCommand::ScheduleOne { worker: worker.clone() } };
    Ok(self.prepare(command, now)?.effects().iter().map(DomainEffect::duplicate).collect())
  }

  /// 準備したステップをメモリへ写す（永続化の照合は呼び出し側が済ませる）。
  fn swap_in(&mut self, step: PreparedStep) -> TransitionOutcome {
    let pools = &mut self.scheduler.pools;
    pools.retain(|pool| !step.removed.iter().any(|(key, _)| *key == pool.repo_key));
    for pool in step.pools {
      match pools.iter().position(|current| current.repo_key == pool.repo_key) {
        | Some(index) => pools[index] = pool,
        | None => pools.push(pool),
      }
    }
    self.scheduler.next_epoch = step.next_epoch;
    self.scheduler.global_paused = step.global_paused;
    self.scheduler.host_budget = step.host_budget;
    self.interns = step.interns;
    self.commit_seq += 1;
    step.outcome
  }

  fn prepare_pool(&self, command: PoolCommand, now: TimestampSecs) -> Result<PreparedStep, GatewayError> {
    match command {
      | PoolCommand::Add { repo, max_workers } => {
        let audit = GatewayAudit::PoolAdded { repo: repo.clone(), max_workers };
        let step =
          self.prepare_scheduler_change(now, |scratch, interns| add_pool_to(scratch, interns, &repo, max_workers))?;
        Ok(step.with_audit(audit))
      },
      | PoolCommand::RegisterWorker { repo, worker } => {
        let audit = GatewayAudit::WorkerRegistered { repo: repo.clone(), worker: worker.clone() };
        let step = self
          .prepare_scheduler_change(now, |scratch, interns| register_worker_to(scratch, interns, &repo, &worker))?;
        Ok(step.with_audit(audit))
      },
      | PoolCommand::Remove { repo } => self.prepare_remove(repo, now),
      | PoolCommand::SetGlobalPaused { paused } => {
        let mut scratch = SchedulerState::new(self.scheduler.host_budget, self.scheduler.next_epoch);
        scratch.set_global_paused(paused);
        let mut step = self.base_step(now);
        step.global_paused = scratch.global_paused;
        Ok(step.with_audit(GatewayAudit::GlobalPauseChanged { paused }))
      },
      | PoolCommand::SetHostBudget { budget } => {
        let mut scratch = SchedulerState::new(self.scheduler.host_budget, self.scheduler.next_epoch);
        scratch.set_host_budget(budget);
        let mut step = self.base_step(now);
        step.host_budget = scratch.host_budget;
        let allows_dispatch = budget.allows_dispatch();
        if allows_dispatch == self.scheduler.host_budget.allows_dispatch() {
          return Ok(step);
        }
        Ok(step.with_audit(GatewayAudit::HostBudgetChanged { allows_dispatch }))
      },
      | PoolCommand::SetPaused { repo, paused } => {
        self.prepare_on_pool(&repo, now, |pool, _| Ok(set_pool_paused(pool, paused)))
      },
      | PoolCommand::Pause { repo } => self.prepare_on_pool(&repo, now, |pool, _| Ok(pause_repo(pool))),
      | PoolCommand::Resume { repo } => self.prepare_on_pool(&repo, now, |pool, _| Ok(resume_repo(pool))),
      | PoolCommand::ReloadMaxWorkers { repo, max_workers } => {
        let audit = GatewayAudit::MaxWorkersReloaded { repo: repo.clone(), max_workers };
        let step = self.prepare_on_pool(&repo, now, |pool, _| {
          apply_max_workers_reload(pool, max_workers)?;
          Ok(TransitionOutcome::empty())
        })?;
        Ok(step.with_audit(audit))
      },
    }
  }

  fn prepare_remove(&self, repo: RepoId, now: TimestampSecs) -> Result<PreparedStep, GatewayError> {
    let repo_key = repo_key_of(&self.interns, &repo)?;
    let mut scratch = self.scheduler.clone();
    scratch.remove_pool(repo_key)?;
    let mut step = self.base_step(now);
    step.audits.push(GatewayAudit::PoolRemoved { repo: repo.clone() });
    step.removed.push((repo_key, repo));
    step.interns = retained(step.interns, scratch.pools.iter());
    Ok(step)
  }

  /// 1 プールを複製して `apply` を適用する。
  fn prepare_on_pool(
    &self,
    repo: &RepoId,
    now: TimestampSecs,
    apply: impl FnOnce(&mut RepoPool, &mut FencingEpoch) -> Result<TransitionOutcome, GatewayError>,
  ) -> Result<PreparedStep, GatewayError> {
    let repo_key = repo_key_of(&self.interns, repo)?;
    let index = self.scheduler.find_pool_index(repo_key).ok_or_else(|| GatewayError::UnknownRepo(repo.clone()))?;
    let mut pool = self.scheduler.pools[index].clone();
    let mut next_epoch = self.scheduler.next_epoch;
    let outcome = apply(&mut pool, &mut next_epoch)?;
    let mut step = self.base_step(now);
    let others = self.scheduler.pools.iter().filter(|other| other.repo_key != repo_key);
    step.interns = retained(step.interns, others.chain(core::iter::once(&pool)));
    step.next_epoch = next_epoch;
    step.outcome_repo = Some(repo_key);
    step.outcome = outcome;
    step.pools.push(pool);
    Ok(step)
  }

  /// プールの追加やワーカー登録など、プールをまたぐ検査が要る遷移を全体の複製に適用する。
  fn prepare_scheduler_change(
    &self,
    now: TimestampSecs,
    apply: impl FnOnce(&mut SchedulerState, &mut InternStaging) -> Result<Option<RepoKey>, GatewayError>,
  ) -> Result<PreparedStep, GatewayError> {
    let mut scratch = self.scheduler.clone();
    let mut staging = self.interns.begin_staging();
    let touched = apply(&mut scratch, &mut staging)?;
    let mut step = self.base_step(now);
    step.interns = retained(staging.commit(), scratch.pools.iter());
    if let Some(repo_key) = touched
      && let Some(index) = scratch.find_pool_index(repo_key)
    {
      step.pools.push(scratch.pools.swap_remove(index));
    }
    Ok(step)
  }

  fn base_step(&self, now: TimestampSecs) -> PreparedStep {
    PreparedStep {
      binding: self.binding,
      base_seq: self.commit_seq,
      prepared_at: now,
      pools: Vec::new(),
      removed: Vec::new(),
      next_epoch: self.scheduler.next_epoch,
      global_paused: self.scheduler.global_paused,
      host_budget: self.scheduler.host_budget,
      interns: self.interns.clone(),
      outcome_repo: None,
      outcome: TransitionOutcome::empty(),
      audits: Vec::new(),
    }
  }
}

fn add_pool_to(
  scratch: &mut SchedulerState,
  interns: &mut InternStaging,
  repo: &RepoId,
  max_workers: MaxWorkers,
) -> Result<Option<RepoKey>, GatewayError> {
  let repo_key = interns.stage_repo(repo)?;
  scratch.add_pool(RepoPool::new(repo_key, max_workers))?;
  Ok(Some(repo_key))
}

fn register_worker_to(
  scratch: &mut SchedulerState,
  interns: &mut InternStaging,
  repo: &RepoId,
  worker: &WorkerId,
) -> Result<Option<RepoKey>, GatewayError> {
  let repo_key = repo_key_of(interns.table(), repo)?;
  let worker_key = interns.stage_worker(worker)?;
  scratch.register_worker(repo_key, worker_key)?;
  Ok(Some(repo_key))
}

fn repo_key_of(interns: &KeyInternTable, repo: &RepoId) -> Result<RepoKey, GatewayError> {
  interns.repo_key(repo).ok_or_else(|| GatewayError::UnknownRepo(repo.clone()))
}

/// `pool`（`interns` で名前を引く）と同じリポジトリ名・同じキーのプールを `gateway` から探す。削除で空いたキーは
/// 同じバッチの追加で使い回されうるので、キーだけでは同じプールか判定できない。
fn identical<'a>(gateway: &'a CoreGateway, interns: &KeyInternTable, pool: &RepoPool) -> Option<&'a RepoPool> {
  let id = interns.repo_id(pool.repo_key)?;
  let key = gateway.interns.repo_key(id).filter(|key| *key == pool.repo_key)?;
  gateway.scheduler.pools.iter().find(|candidate| candidate.repo_key == key)
}

fn repo_id_of(interns: &KeyInternTable, key: RepoKey) -> Result<RepoId, GatewayError> {
  interns
    .repo_id(key)
    .cloned()
    .ok_or(GatewayError::Interning(IdError::ConflictingMapping { id: key.get().to_string() }))
}

/// キー対応表を、遷移後に存在するプールとスロットだけに絞る（`repo_state`・`worker_slots` の行と一致させる）。
fn retained<'a>(mut interns: KeyInternTable, pools: impl Iterator<Item = &'a RepoPool>) -> KeyInternTable {
  let mut repos: Vec<RepoKey> = Vec::new();
  let mut workers: Vec<WorkerKey> = Vec::new();
  for pool in pools {
    repos.push(pool.repo_key);
    workers.extend(pool.slots.iter().map(|slot| slot.worker_key));
  }
  interns.retain_only(&repos, &workers);
  interns
}
