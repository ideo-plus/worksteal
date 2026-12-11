//! `KeyInternTable` への仮登録（プールの追加・ワーカーの登録で発行するキー）。

use worksteal_domain::{RepoKey, WorkerKey};

use super::{IdError, KeyInternTable, RepoId, WorkerId};

/// 元の表の複製に新しい対応を仮登録する。`commit` で仮登録を含む表を返し、確定しないまま捨てれば
/// （`rollback` か `drop`）元の表は 1 ビットも変わらない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InternStaging {
  table: KeyInternTable,
  staged_repos: Vec<RepoId>,
  staged_workers: Vec<WorkerId>,
}

impl InternStaging {
  pub(super) const fn new(table: KeyInternTable) -> Self {
    Self { table, staged_repos: Vec::new(), staged_workers: Vec::new() }
  }

  /// 仮登録を含む表（参照のみ）。
  pub const fn table(&self) -> &KeyInternTable {
    &self.table
  }

  /// 既存のキーを返すか、新しいキーを仮登録する。
  pub fn stage_repo(&mut self, id: &RepoId) -> Result<RepoKey, IdError> {
    if let Some(key) = self.table.repo_key(id) {
      return Ok(key);
    }
    let key = self.table.intern_repo(id)?;
    self.staged_repos.push(id.clone());
    Ok(key)
  }

  /// 既存のキーを返すか、全プール横断で一意な新しいキーを仮登録する。
  pub fn stage_worker(&mut self, id: &WorkerId) -> Result<WorkerKey, IdError> {
    if let Some(key) = self.table.worker_key(id) {
      return Ok(key);
    }
    let key = self.table.intern_worker(id)?;
    self.staged_workers.push(id.clone());
    Ok(key)
  }

  /// 仮登録したリポジトリ。
  pub fn staged_repos(&self) -> &[RepoId] {
    &self.staged_repos
  }

  /// 仮登録したワーカー。
  pub fn staged_workers(&self) -> &[WorkerId] {
    &self.staged_workers
  }

  /// 仮登録を確定した表を返す。
  pub fn commit(self) -> KeyInternTable {
    self.table
  }

  /// 仮登録を捨て、捨てた対応の数（リポジトリ・ワーカー）を返す。元の表は変わらない。
  pub fn rollback(self) -> (usize, usize) {
    (self.staged_repos.len(), self.staged_workers.len())
  }
}
