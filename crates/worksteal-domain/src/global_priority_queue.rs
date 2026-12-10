//! リポジトリプール内で共有する 4 段階優先度付きグローバルキュー。

use alloc::vec::Vec;

use crate::TaskKey;

/// 同一 `RepoPool` 内の共有待機タスクキュー（投入順を保持し選択時に優先度で選ぶ）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalPriorityQueue {
  /// 投入順のタスクキー列。
  pub entries: Vec<TaskKey>,
}

impl GlobalPriorityQueue {
  /// 空の `GlobalPriorityQueue` を生成する。
  pub const fn new() -> Self {
    Self { entries: Vec::new() }
  }

  /// キューが空かを返す。
  pub fn is_empty(&self) -> bool {
    self.entries.is_empty()
  }

  /// キュー内の要素数を返す。
  pub fn len(&self) -> usize {
    self.entries.len()
  }

  /// 重複を避けて末尾へタスクキーを追加する。
  pub fn push_unique(&mut self, key: TaskKey) {
    let mut i: usize = 0;
    while i < self.entries.len() {
      if self.entries[i] == key {
        return;
      }
      i += 1;
    }
    self.entries.push(key);
  }

  /// 指定されたタスクキーをキューから取り除く。
  pub fn remove_key(&mut self, key: TaskKey) {
    let mut next: Vec<TaskKey> = Vec::new();
    let mut i: usize = 0;
    while i < self.entries.len() {
      let cur = self.entries[i];
      if cur != key {
        next.push(cur);
      }
      i += 1;
    }
    self.entries = next;
  }
}

impl Default for GlobalPriorityQueue {
  fn default() -> Self {
    Self::new()
  }
}
