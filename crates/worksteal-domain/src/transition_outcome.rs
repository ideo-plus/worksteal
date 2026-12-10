//! 状態遷移関数が返すイベントと副作用の組。

use alloc::vec::Vec;

use crate::{DomainEffect, DomainEvent};

/// 純粋状態遷移の結果として生成されるイベント列および副作用列。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionOutcome {
  /// 発生したドメインイベント列。
  pub events: Vec<DomainEvent>,
  /// Imperative Shell へ実行要求する副作用列。
  pub effects: Vec<DomainEffect>,
}

impl TransitionOutcome {
  /// 空の遷移結果を生成する。
  pub const fn empty() -> Self {
    Self { events: Vec::new(), effects: Vec::new() }
  }

  /// イベントを 1 件追加する。
  pub fn push_event(&mut self, event: DomainEvent) {
    self.events.push(event);
  }

  /// 副作用を 1 件追加する。
  pub fn push_effect(&mut self, effect: DomainEffect) {
    self.effects.push(effect);
  }
}

impl Default for TransitionOutcome {
  fn default() -> Self {
    Self::empty()
  }
}
