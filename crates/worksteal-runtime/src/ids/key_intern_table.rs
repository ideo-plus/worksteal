//! `RepoId ⇔ RepoKey`・`WorkerId ⇔ WorkerKey` の双方向インターン表。

use std::collections::BTreeMap;

use worksteal_domain::{RepoKey, WorkerKey};

use super::{IdError, InternStaging, RepoId, WorkerId};

/// 外部識別子と不透明整数キーの双方向対応。`WorkerKey` はプールをまたいで一意に発行する。
///
/// 新しいキーは既存の最大キー + 1 で発行する。永続化の正本は `repo_state` と `worker_slots` の行である。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyInternTable {
  repo_keys: BTreeMap<RepoId, RepoKey>,
  repo_ids: BTreeMap<RepoKey, RepoId>,
  worker_keys: BTreeMap<WorkerId, WorkerKey>,
  worker_ids: BTreeMap<WorkerKey, WorkerId>,
}

impl KeyInternTable {
  /// 空の表を作る。
  pub fn new() -> Self {
    Self::default()
  }

  /// `RepoId` のキーを返す。
  pub fn repo_key(&self, id: &RepoId) -> Option<RepoKey> {
    self.repo_keys.get(id).copied()
  }

  /// `RepoKey` の識別子を返す。
  pub fn repo_id(&self, key: RepoKey) -> Option<&RepoId> {
    self.repo_ids.get(&key)
  }

  /// `WorkerId` のキーを返す。
  pub fn worker_key(&self, id: &WorkerId) -> Option<WorkerKey> {
    self.worker_keys.get(id).copied()
  }

  /// `WorkerKey` の識別子を返す。
  pub fn worker_id(&self, key: WorkerKey) -> Option<&WorkerId> {
    self.worker_ids.get(&key)
  }

  /// 複製に仮登録を始める（`self` は変えない）。
  pub fn begin_staging(&self) -> InternStaging {
    InternStaging::new(self.clone())
  }

  /// 既存のキーを返すか、新しいキーを発行する。
  pub fn intern_repo(&mut self, id: &RepoId) -> Result<RepoKey, IdError> {
    if let Some(key) = self.repo_key(id) {
      return Ok(key);
    }
    let key = next_key(self.repo_ids.keys().next_back().map(|k| k.get()), RepoKey::new)?;
    self.bind_repo(id.clone(), key)?;
    Ok(key)
  }

  /// 既存のキーを返すか、全プール横断で一意な新しいキーを発行する。
  pub fn intern_worker(&mut self, id: &WorkerId) -> Result<WorkerKey, IdError> {
    if let Some(key) = self.worker_key(id) {
      return Ok(key);
    }
    let key = next_key(self.worker_ids.keys().next_back().map(|k| k.get()), WorkerKey::new)?;
    self.bind_worker(id.clone(), key)?;
    Ok(key)
  }

  /// 永続化済みの対応を登録する。識別子とキーのどちらかが別の相手と対応済みなら拒否する。
  pub fn bind_repo(&mut self, id: RepoId, key: RepoKey) -> Result<(), IdError> {
    if self.repo_keys.contains_key(&id) || self.repo_ids.contains_key(&key) {
      return Err(IdError::ConflictingMapping { id: id.to_string() });
    }
    self.repo_keys.insert(id.clone(), key);
    self.repo_ids.insert(key, id);
    Ok(())
  }

  /// 永続化済みの対応を登録する。識別子とキーのどちらかが別の相手と対応済みなら拒否する。
  pub fn bind_worker(&mut self, id: WorkerId, key: WorkerKey) -> Result<(), IdError> {
    if self.worker_keys.contains_key(&id) || self.worker_ids.contains_key(&key) {
      return Err(IdError::ConflictingMapping { id: id.to_string() });
    }
    self.worker_keys.insert(id.clone(), key);
    self.worker_ids.insert(key, id);
    Ok(())
  }

  /// 与えたキーに含まれない対応を捨てる（プールやスロットが消えたあと、表を永続化済みの行と一致させる）。
  pub fn retain_only(&mut self, repos: &[RepoKey], workers: &[WorkerKey]) {
    self.repo_ids.retain(|key, _| repos.contains(key));
    self.repo_keys.retain(|_, key| repos.contains(key));
    self.worker_ids.retain(|key, _| workers.contains(key));
    self.worker_keys.retain(|_, key| workers.contains(key));
  }
}

fn next_key<K, E>(max: Option<u32>, make: impl Fn(u32) -> Result<K, E>) -> Result<K, IdError> {
  let raw = max.map_or(Some(1), |m| m.checked_add(1)).ok_or(IdError::KeySpaceExhausted)?;
  make(raw).map_err(|_| IdError::KeySpaceExhausted)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn worker_keys_are_unique_across_interning_and_conflicts_are_rejected() {
    let mut table = KeyInternTable::new();
    let a = WorkerId::parse("worker-a").expect("id");
    let b = WorkerId::parse("worker-b").expect("id");
    let ka = table.intern_worker(&a).expect("a");
    let kb = table.intern_worker(&b).expect("b");
    assert_ne!(ka, kb);
    assert_eq!(table.intern_worker(&a), Ok(ka));
    assert_eq!(table.worker_id(kb), Some(&b));
    let c = WorkerId::parse("worker-c").expect("id");
    assert!(matches!(table.bind_worker(c, ka), Err(IdError::ConflictingMapping { .. })));
  }

  #[test]
  fn staging_commits_or_discards_new_mappings_without_touching_the_original() {
    let mut table = KeyInternTable::new();
    let a = WorkerId::parse("worker-a").expect("id");
    let ka = table.intern_worker(&a).expect("a");
    let repo = RepoId::parse("o/r").expect("repo");
    let b = WorkerId::parse("worker-b").expect("id");
    let mut staging = table.begin_staging();
    assert_eq!(staging.stage_worker(&a), Ok(ka));
    let kb = staging.stage_worker(&b).expect("b");
    staging.stage_repo(&repo).expect("repo");
    assert_eq!(staging.staged_workers(), std::slice::from_ref(&b));
    assert_eq!(staging.staged_repos(), std::slice::from_ref(&repo));
    assert_eq!(staging.clone().rollback(), (1, 1));
    assert_eq!(table.worker_key(&b), None);
    let committed = staging.commit();
    assert_eq!(committed.worker_key(&b), Some(kb));
    assert!(committed.repo_key(&repo).is_some());
    assert_eq!(table.repo_key(&repo), None);
  }

  #[test]
  fn repo_key_space_exhaustion_is_reported() {
    let mut table = KeyInternTable::new();
    let max = RepoKey::new(u32::MAX).expect("key");
    table.bind_repo(RepoId::parse("o/a").expect("id"), max).expect("bind");
    assert_eq!(table.intern_repo(&RepoId::parse("o/b").expect("id")), Err(IdError::KeySpaceExhausted));
  }
}
