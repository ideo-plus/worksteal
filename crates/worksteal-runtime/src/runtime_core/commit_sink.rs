//! 核が確定を書き込む先（本番は `SqliteStore`、dry-run は `DryRunSink`）。

use worksteal_domain::TimestampSecs;

use super::InterruptState;
use crate::{CommitBatch, CommitReceipt, IdempotencyKey, PreparedStep, SqliteStore, StoreError};

/// 確定の書き込み口。`EMITS_REQUESTS` が偽の核（計画の核。dry-run と観測モード）は、どの入力でもポート要求を
/// 1 つも出さず（要求はすべて `RuntimeCore::request` を通り、そこで落とす）、割当の判定（`assign_one` とその下流の
/// 割当・引き継ぎ・エスカレーション）の確定を計画として書くだけでメモリに取り込まない。
pub trait CommitSink {
  /// ポート要求を出し、割当の判定の確定を取り込むか（計画の核は `false`）。
  const EMITS_REQUESTS: bool;

  /// 計画として積んだステップを取り出す（計画の核だけが積む。ループは取り出して構造化ログに出し、捨てる）。
  fn drain_planned(&mut self) -> Vec<super::PlannedOperation> {
    Vec::new()
  }

  /// ドメインの差分と行の束を 1 トランザクションで書く。
  fn persist(&mut self, step: PreparedStep, batch: &CommitBatch) -> Result<CommitReceipt, StoreError>;

  /// ドメインの差分を伴わない行の束（拒否の監査・通知・Outbox の状態遷移）を小さなトランザクションで書き、
  /// 既存のキーと重なって挿入しなかった Outbox 行のキーを返す。
  fn persist_side(&mut self, batch: &CommitBatch, at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError>;

  /// 保持期限を過ぎた行を刈り込む（`TimerInput::Maintenance`）。`webhook_before` より前に受けた Webhook の処理済み
  /// 記録と、`audit_before` より前の監査行（再読込失敗の監査行は通知キーの通し番号に使うので残す）を消し、
  /// WAL をチェックポイントする。
  fn prune(&mut self, webhook_before: TimestampSecs, audit_before: TimestampSecs) -> Result<(), StoreError>;

  /// 未起動が確定した予約を除いた、タスクの直近の担当を読み戻す。
  fn latest_owner(
    &self,
    repo: &crate::RepoId,
    task: &crate::TaskUlid,
  ) -> Result<Option<crate::DispatchRecord>, StoreError>;

  /// 指定したリポジトリ・タスク・世代の起動成功が永続化されているか。
  fn launch_confirmed(
    &self,
    repo: &crate::RepoId,
    task: &crate::TaskUlid,
    epoch: worksteal_domain::FencingEpoch,
  ) -> Result<bool, StoreError>;

  /// 元担当の停止命令の配送状態。
  fn interrupt_state(&self, key: &IdempotencyKey) -> Result<InterruptState, StoreError>;

  /// `dead_letter` 状態の旧停止命令を読み戻す（明示回復時の再試行用）。
  fn dead_letter_interrupt(&self, key: &IdempotencyKey) -> Result<Option<crate::OutboxRecord>, StoreError>;

  /// Outbox の行数を状態の列の値（`pending` など）ごとに返す（`worksteal_outbox_entries`）。
  fn outbox_counts(&self) -> Result<Vec<(String, u64)>, StoreError>;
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

  fn prune(&mut self, webhook_before: TimestampSecs, audit_before: TimestampSecs) -> Result<(), StoreError> {
    SqliteStore::prune(self, webhook_before, audit_before).map(|_| ())
  }

  fn latest_owner(
    &self,
    repo: &crate::RepoId,
    task: &crate::TaskUlid,
  ) -> Result<Option<crate::DispatchRecord>, StoreError> {
    self.read_latest_owner(repo, task)
  }

  fn launch_confirmed(
    &self,
    repo: &crate::RepoId,
    task: &crate::TaskUlid,
    epoch: worksteal_domain::FencingEpoch,
  ) -> Result<bool, StoreError> {
    SqliteStore::launch_confirmed(self, repo, task, epoch)
  }

  fn interrupt_state(&self, key: &crate::IdempotencyKey) -> Result<InterruptState, crate::StoreError> {
    Ok(match SqliteStore::interrupt_status(self, key)? {
      | Some((status, _)) if status == "delivered" => InterruptState::Delivered,
      | Some((status, error)) if status == "dead_letter" || error.as_deref() == Some("LocatedStopFailed") => {
        InterruptState::DeadLetter
      },
      | _ => InterruptState::Pending,
    })
  }

  fn dead_letter_interrupt(
    &self,
    key: &crate::IdempotencyKey,
  ) -> Result<Option<crate::OutboxRecord>, crate::StoreError> {
    SqliteStore::read_dead_letter_interrupt(self, key)
  }

  fn outbox_counts(&self) -> Result<Vec<(String, u64)>, StoreError> {
    SqliteStore::outbox_counts(self)
  }
}
