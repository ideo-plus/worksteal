//! Outbox の配送結果。

use crate::{DeliveryOutcome, IdempotencyKey};

/// 1 行の配送の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryInput {
  /// 配送した行。
  pub key: IdempotencyKey,
  /// 結果。
  pub outcome: DeliveryOutcome,
}
