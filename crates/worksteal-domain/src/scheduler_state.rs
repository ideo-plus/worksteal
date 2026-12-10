//! マルチリポジトリ調停を担うルート集約 `SchedulerState`。

use alloc::vec::Vec;

use crate::{DomainError, FencingEpoch, GlobalHostBudget, RepoKey, RepoPool, WorkerKey, is_well_formed};

/// 複数 `RepoPool`・グローバルホスト資源予算・単調増加 `next_epoch` を保持するルート集約。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerState {
  /// 管理対象リポジトリプール一覧（`RepoKey` 一意）。
  pub pools: Vec<RepoPool>,
  /// 全リポジトリ横断のホスト資源予算。
  pub host_budget: GlobalHostBudget,
  /// デーモン全体の一時停止フラグ。
  pub global_paused: bool,
  /// 次に発行される単調増加フェンシング世代番号。
  pub next_epoch: FencingEpoch,
}

impl SchedulerState {
  /// 初期状態の `SchedulerState` を生成する。
  pub const fn new(host_budget: GlobalHostBudget, initial_epoch: FencingEpoch) -> Self {
    Self { pools: Vec::new(), host_budget, global_paused: false, next_epoch: initial_epoch }
  }

  /// `RepoKey` の重複を拒否して新しい `RepoPool` を登録する。
  ///
  /// 検査順は `DuplicateRepoKey` → `DuplicateWorkerKey`（取り込むプールのワーカーが既存プールに登録済み）→
  /// `StaleEpoch` → `PoolNotWellFormed` とし、すべて状態を変更する前に判定する。
  ///
  /// 取り込むプールの有効リースはすべて `next_epoch` より厳密に小さい世代でなければならず（不変条件 5）、違反時は
  /// `StaleEpoch` で拒否する。解放済みリースを含む発行済み世代の最大値は、呼び出し側が永続化済みの
  /// `scheduler_meta.next_epoch` を `SchedulerState::new` へ復元することで保証する。残りの整合条件は
  /// `is_well_formed` で検査し、違反時は `PoolNotWellFormed` で拒否する（永続化からの復元もこの関数を通す）。
  pub fn add_pool(&mut self, pool: RepoPool) -> Result<(), DomainError> {
    let mut i: usize = 0;
    let mut duplicate = false;
    while i < self.pools.len() {
      if self.pools[i].repo_key == pool.repo_key {
        duplicate = true;
      }
      i += 1;
    }
    if duplicate {
      return Err(DomainError::DuplicateRepoKey);
    }
    if self.shares_worker_key(&pool) {
      return Err(DomainError::DuplicateWorkerKey);
    }
    if has_lease_not_below(&pool, self.next_epoch) {
      return Err(DomainError::StaleEpoch);
    }
    if !is_well_formed(&pool, self.next_epoch) {
      return Err(DomainError::PoolNotWellFormed);
    }
    self.pools.push(pool);
    Ok(())
  }

  /// `target_repo` のプールを外して返す。
  ///
  /// 検査順は `RepoNotFound` → `RepoHasBusyWorkers`（稼働ワーカーが残存する）とし、すべて状態を変更する前に判定する。
  pub fn remove_pool(&mut self, target_repo: RepoKey) -> Result<RepoPool, DomainError> {
    let Some(target_idx) = self.find_pool_index(target_repo) else {
      return Err(DomainError::RepoNotFound);
    };
    if self.pools[target_idx].busy_count() > 0 {
      return Err(DomainError::RepoHasBusyWorkers);
    }
    let mut kept: Vec<RepoPool> = Vec::new();
    let mut removed: Option<RepoPool> = None;
    let mut i: usize = 0;
    while i < self.pools.len() {
      let placeholder = RepoPool::new(self.pools[i].repo_key, self.pools[i].max_workers);
      let taken = core::mem::replace(&mut self.pools[i], placeholder);
      if i == target_idx {
        removed = Some(taken);
      } else {
        kept.push(taken);
      }
      i += 1;
    }
    self.pools = kept;
    match removed {
      | Some(pool) => Ok(pool),
      | None => Err(DomainError::RepoNotFound),
    }
  }

  /// 全リポジトリ横断のホスト資源予算を更新する。
  pub const fn set_host_budget(&mut self, budget: GlobalHostBudget) {
    self.host_budget = budget;
  }

  /// デーモン全体の `pause` / `resume` 状態を更新する。
  pub const fn set_global_paused(&mut self, paused: bool) {
    self.global_paused = paused;
  }

  /// いずれかのプールに `WorkerKey` が登録済みかを判定する。
  fn has_worker_key(&self, target_worker: WorkerKey) -> bool {
    let mut i: usize = 0;
    while i < self.pools.len() {
      if pool_has_worker_key(&self.pools[i], target_worker) {
        return true;
      }
      i += 1;
    }
    false
  }

  /// 取り込むプールのワーカーのいずれかが、既存のプールに登録済みかを判定する。
  fn shares_worker_key(&self, pool: &RepoPool) -> bool {
    let mut s: usize = 0;
    while s < pool.slots.len() {
      if self.has_worker_key(pool.slots[s].worker_key) {
        return true;
      }
      s += 1;
    }
    false
  }

  /// プールをまたいで `WorkerKey` の一意性を検査し、`target_repo` のプールへワーカーを登録する。
  ///
  /// 検査順は `RepoNotFound` → `DuplicateWorkerKey` → プール内の検査（`WorkerCapacityExceeded`）とする。
  /// `SchedulerState` が管理するプールへのワーカー登録は、`RepoPool::register_worker` を直接呼ばずにこの関数を通す。
  pub fn register_worker(&mut self, target_repo: RepoKey, target_worker: WorkerKey) -> Result<(), DomainError> {
    let Some(pool_idx) = self.find_pool_index(target_repo) else {
      return Err(DomainError::RepoNotFound);
    };
    if self.has_worker_key(target_worker) {
      return Err(DomainError::DuplicateWorkerKey);
    }
    self.pools[pool_idx].register_worker(target_worker)
  }

  /// `RepoKey` に対応するプールのインデックスを検索する。
  pub fn find_pool_index(&self, target_repo: RepoKey) -> Option<usize> {
    let mut i: usize = 0;
    while i < self.pools.len() {
      if self.pools[i].repo_key == target_repo {
        return Some(i);
      }
      i += 1;
    }
    None
  }
}

/// プールに `next_epoch` 以上の世代の有効リースがあるかを判定する。
fn has_lease_not_below(pool: &RepoPool, next_epoch: FencingEpoch) -> bool {
  let mut t: usize = 0;
  while t < pool.tasks.len() {
    if let Some(lease) = pool.tasks[t].active_lease
      && lease.epoch.get() >= next_epoch.get()
    {
      return true;
    }
    t += 1;
  }
  false
}

/// プールに `WorkerKey` のスロットがあるかを判定する。
fn pool_has_worker_key(pool: &RepoPool, target_worker: WorkerKey) -> bool {
  let mut j: usize = 0;
  while j < pool.slots.len() {
    if pool.slots[j].worker_key == target_worker {
      return true;
    }
    j += 1;
  }
  false
}
