//! 核が確定を書き込む先（本番は `SqliteStore`、dry-run は `DryRunSink`）。

use worksteal_domain::TimestampSecs;

use crate::{CommitBatch, CommitReceipt, IdempotencyKey, PreparedStep, SqliteStore, StoreError};

/// 確定の書き込み口。`EMITS_REQUESTS` が偽の核は、どの入力でもポート要求を 1 つも出さない
/// （要求はすべて `RuntimeCore::request` を通り、そこで落とす）。
pub trait CommitSink {
  /// ポート要求を出すか（dry-run は `false`）。
  const EMITS_REQUESTS: bool;

  /// ドメインの差分と行の束を 1 トランザクションで書く。
  fn persist(&mut self, step: PreparedStep, batch: &CommitBatch) -> Result<CommitReceipt, StoreError>;

  /// ドメインの差分を伴わない行の束（拒否の監査・通知・Outbox の状態遷移）を小さなトランザクションで書き、
  /// 既存のキーと重なって挿入しなかった Outbox 行のキーを返す。
  fn persist_side(&mut self, batch: &CommitBatch, at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError>;
}

impl CommitSink for SqliteStore {
  const EMITS_REQUESTS: bool = true;

  fn persist(&mut self, step: PreparedStep, batch: &CommitBatch) -> Result<CommitReceipt, StoreError> {
    self.commit(step, batch).map_err(|failure| {
      let (error, _) = *failure;
      error
    })
  }

  fn persist_side(&mut self, batch: &CommitBatch, at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError> {
    self.record_side(batch, at)
  }
}
