//! ワーカー固有のローカルタスク deque。

use alloc::vec::Vec;

use crate::TaskKey;

/// ワーカー固有の追撃修正・レビュー対応・派生子タスクキュー。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDeque {
  /// 先頭から順に取り出す待機中タスクキー列。
  pub entries: Vec<TaskKey>,
}

impl LocalDeque {
  /// 空の `LocalDeque` を生成する。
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

  /// キュー内の全タスクキーを取り出して空にする。
  pub fn drain_all(&mut self) -> Vec<TaskKey> {
    let mut drained: Vec<TaskKey> = Vec::new();
    let mut i: usize = 0;
    while i < self.entries.len() {
      drained.push(self.entries[i]);
      i += 1;
    }
    self.entries = Vec::new();
    drained
  }
}

impl Default for LocalDeque {
  fn default() -> Self {
    Self::new()
  }
}
