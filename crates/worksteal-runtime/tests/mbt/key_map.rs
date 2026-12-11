//! Quint の整数キー ⇔ Rust の ID（全単射）。
//!
//! タスクのキーは核が発行する（決定的な乱数部の単調 ULID）ので、`Enqueued` の応答で Quint のキーと結ぶ。
//! ワーカーは起動時のスロットの順（リポジトリ 1 の 2 本が Quint の 1・2、リポジトリ 2 の 1 本が 3）で結ぶ。
//! Issue と PR の番号はそのまま使う（GitHub の番号はリポジトリごとだが、Quint は全体で 1 つの空間として扱う）。

use std::collections::BTreeMap;

use worksteal_domain::{IssueNumber, PrNumber, TaskKey};
use worksteal_runtime::{RepoId, TaskUlid, WorkerId};

/// Quint のリポジトリ 1・2 の名前。
pub const REPO_NAMES: [&str; 2] = ["mbt/repo-one", "mbt/repo-two"];

/// キーの対応表。
#[derive(Debug, Default, Clone)]
pub struct KeyMap {
  tasks: BTreeMap<u64, TaskUlid>,
  workers: BTreeMap<u64, WorkerId>,
}

impl KeyMap {
  /// Quint のリポジトリ番号（1・2）。
  pub fn repo(quint: u64) -> Result<RepoId, String> {
    let index = usize::try_from(quint).ok().and_then(|n| n.checked_sub(1)).ok_or(format!("repo {quint}"))?;
    let name = REPO_NAMES.get(index).ok_or_else(|| format!("unknown Quint repo {quint}"))?;
    RepoId::parse(name).map_err(|error| error.to_string())
  }

  /// Issue 番号。
  pub fn issue(quint: u64) -> Result<IssueNumber, String> {
    IssueNumber::new(quint).map_err(|error| format!("issue {quint}: {error:?}"))
  }

  /// PR 番号。
  pub fn pr(quint: u64) -> Result<PrNumber, String> {
    PrNumber::new(quint).map_err(|error| format!("pr {quint}: {error:?}"))
  }

  /// 投入の応答で結ぶ。
  pub fn bind_task(&mut self, quint: u64, task: TaskUlid) -> Result<(), String> {
    if self.tasks.values().any(|known| *known == task) || self.tasks.contains_key(&quint) {
      return Err(format!("task {quint} → {} breaks the bijection", task.as_str()));
    }
    self.tasks.insert(quint, task);
    Ok(())
  }

  /// 起動時のワーカーを結ぶ。
  pub fn bind_worker(&mut self, quint: u64, worker: WorkerId) {
    self.workers.insert(quint, worker);
  }

  /// ワーカーの対応を外す（Rust がスロットを捨てた）。
  pub fn unbind_worker(&mut self, quint: u64) {
    self.workers.remove(&quint);
  }

  /// Quint のタスク → ULID。
  pub fn task(&self, quint: u64) -> Option<&TaskUlid> {
    self.tasks.get(&quint)
  }

  /// Rust のタスクキー → Quint のキー。
  pub fn quint_task(&self, key: TaskKey) -> Option<u64> {
    self.tasks.iter().find(|(_, ulid)| ulid.to_key() == key).map(|(quint, _)| *quint)
  }

  /// Quint のワーカー → ID。
  pub fn worker(&self, quint: u64) -> Result<&WorkerId, String> {
    self.workers.get(&quint).ok_or_else(|| format!("unknown Quint worker {quint}"))
  }

  /// Rust のワーカー → Quint の番号。
  pub fn quint_worker(&self, worker: &WorkerId) -> Option<u64> {
    self.workers.iter().find(|(_, id)| *id == worker).map(|(quint, _)| *quint)
  }

  /// 結んだワーカー。
  pub fn workers(&self) -> impl Iterator<Item = (u64, &WorkerId)> {
    self.workers.iter().map(|(q, id)| (*q, id))
  }
}
