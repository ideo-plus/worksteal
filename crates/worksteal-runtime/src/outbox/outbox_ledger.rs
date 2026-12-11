//! 未完了の Outbox 行のメモリ上の写し（確定順）。

use worksteal_domain::TimestampSecs;

use super::{OutboxRecord, OutboxTransition};
use crate::IdempotencyKey;

/// 未完了（`Pending`・`InFlight`・`FailedRetry`）の行だけを確定順に持つ。完了した行は DB にだけ残る。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutboxLedger {
  rows: Vec<OutboxRecord>,
}

impl OutboxLedger {
  /// 復元した未完了の行（確定順）から作る。
  pub fn from_open_rows(rows: Vec<OutboxRecord>) -> Self {
    Self { rows: rows.into_iter().filter(|row| row.status.is_open()).collect() }
  }

  /// 未完了の行。
  pub fn rows(&self) -> &[OutboxRecord] {
    &self.rows
  }

  /// キーで引く。
  pub fn get(&self, key: &IdempotencyKey) -> Option<&OutboxRecord> {
    self.rows.iter().find(|row| &row.key == key)
  }

  /// `now` の時点で配送要求を出してよい行のキー（確定順）。
  pub fn due_keys(&self, now: TimestampSecs) -> Vec<IdempotencyKey> {
    self.rows.iter().filter(|row| row.status.is_due(now)).map(|row| row.key.clone()).collect()
  }

  /// 確定した新しい行を足す。DB が既存キーとして挿入を見送った行は呼び出し側が除いて渡す。
  pub fn insert(&mut self, row: OutboxRecord) {
    if self.get(&row.key).is_none() && row.status.is_open() {
      self.rows.push(row);
    }
  }

  /// 永続化した遷移を適用する。完了した行は取り除く。
  pub fn apply(&mut self, transition: &OutboxTransition) {
    if let Some(index) = self.rows.iter().position(|row| row.key == transition.key) {
      let next = self.rows[index].advanced(transition);
      if next.status.is_open() {
        self.rows[index] = next;
      } else {
        self.rows.remove(index);
      }
    }
  }
}
