//! `SqliteStore::commit` の受領証。

use super::PersistedStep;
use crate::IdempotencyKey;

/// 永続化の証明と、既存のキーと重なって挿入しなかった Outbox 行。
#[derive(Debug)]
pub struct CommitReceipt {
  /// 永続化済みのステップ（`CoreGateway::commit` に渡す）。
  pub step: PersistedStep,
  /// 既に同じ冪等キーの行があったので挿入しなかったキー。
  pub skipped: Vec<IdempotencyKey>,
}
