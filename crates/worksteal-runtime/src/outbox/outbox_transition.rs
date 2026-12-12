//! Outbox 行 1 件の状態遷移（永続化の単位）。

use super::OutboxStatus;
use crate::IdempotencyKey;

/// `outbox_entries` の 1 行を `status` へ進める。`attempts` は遷移後の配送回数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxTransition {
  /// 照合して停止対象と確定した dispatch。
  pub located_dispatch: Option<crate::DispatchId>,
  /// 対象の行。
  pub key: IdempotencyKey,
  /// 遷移後の状態。
  pub status: OutboxStatus,
  /// 遷移後の配送回数。
  pub attempts: u32,
  /// 直近の失敗の種類（`PortErrorKind` の名前）。
  pub last_error: Option<String>,
}
