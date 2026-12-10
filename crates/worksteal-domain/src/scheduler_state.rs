//! マルチリポジトリ調停を担うルート集約 `SchedulerState`。

use alloc::vec::Vec;

use crate::{DomainError, FencingEpoch, GlobalHostBudget, RepoKey, RepoPool};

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
  /// 取り込むプールの有効リースはすべて `next_epoch` より厳密に小さい世代でなければならず（不変条件 5）、違反時は
  /// `StaleEpoch` で拒否する。解放済みリースを含む発行済み世代の最大値は、呼び出し側が永続化済みの
  /// `scheduler_meta.next_epoch` を `SchedulerState::new` へ復元することで保証する。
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
    let mut t: usize = 0;
    while t < pool.tasks.len() {
      if let Some(lease) = pool.tasks[t].active_lease
        && lease.epoch.get() >= self.next_epoch.get()
      {
        return Err(DomainError::StaleEpoch);
      }
      t += 1;
    }
    self.pools.push(pool);
    Ok(())
  }

  /// デーモン全体の `pause` / `resume` 状態を更新する。
  pub const fn set_global_paused(&mut self, paused: bool) {
    self.global_paused = paused;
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
