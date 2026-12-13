//! 届いた連絡を記録する担当 Orca Bot。

use std::collections::{BTreeSet, VecDeque};

use crate::{IdempotencyKey, LieutenantMessage, LieutenantNotifierPort, PortError};

/// 届いた連絡を記録する担当 Orca Bot。失敗させた試行は `delivered` に残らない。
#[derive(Debug, Default)]
pub struct FakeNotifier {
  failures: VecDeque<PortError>,
  delivered: Vec<LieutenantMessage>,
  attempts: usize,
}

impl FakeNotifier {
  /// 何でも受け取る担当 Orca Bot を作る。
  pub fn new() -> Self {
    Self::default()
  }

  /// 次の配送 1 回を `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next(&mut self, error: PortError) {
    self.failures.push_back(error);
  }

  /// 届いた連絡（同じ冪等キーの再送も 1 件ずつ）。
  pub fn delivered(&self) -> &[LieutenantMessage] {
    &self.delivered
  }

  /// 失敗を含む配送の試行回数。
  pub const fn attempts(&self) -> usize {
    self.attempts
  }

  /// 意味上の配送回数（届いた連絡の異なる冪等キーの数）。
  pub fn distinct_keys(&self) -> usize {
    self.delivered.iter().map(|m| &m.idempotency_key).collect::<BTreeSet<&IdempotencyKey>>().len()
  }
}

impl LieutenantNotifierPort for FakeNotifier {
  fn deliver(&mut self, message: &LieutenantMessage) -> Result<(), PortError> {
    self.attempts = self.attempts.saturating_add(1);
    if let Some(error) = self.failures.pop_front() {
      return Err(error);
    }
    self.delivered.push(message.clone());
    Ok(())
  }
}
