//! 刈り込みで消した行数。

/// `SqliteStore::prune` の結果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrunedRows {
  /// 消した `webhook_dedup` の行。
  pub webhooks: u64,
  /// 消した `audit_events` の行。
  pub audits: u64,
}
