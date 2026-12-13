//! `TimerInput::Maintenance`：Webhook の処理済み記録と監査行の保持期限での刈り込み、WAL のチェックポイント。

use worksteal_domain::TimestampSecs;

use super::{CommitSink, FatalError, RuntimeCore, RuntimeOutputs};

const SECS_PER_DAY: u64 = 86_400;

impl<S: CommitSink> RuntimeCore<S> {
  /// `storage.webhook_dedup_ttl_sec` より古い処理済み記録を DB とメモリの両方から消し、`storage.retention_days`
  /// より古い監査行を消す。メモリの記録だけを残すと、DB にない配送の重複排除が再起動の前後で食い違うため両方を消す。
  pub(super) fn maintain(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let storage = self.config.current().storage();
    let webhook_before = TimestampSecs::new(now.get().saturating_sub(storage.webhook_dedup_ttl_sec.get()));
    let retention = u64::from(storage.retention_days).saturating_mul(SECS_PER_DAY);
    let audit_before = TimestampSecs::new(now.get().saturating_sub(retention));
    if let Err(error) = self.sink.prune(webhook_before, audit_before) {
      out.fatal = Some(FatalError::Store(error));
      return;
    }
    self.webhooks.retain(|id, received_at| *received_at >= webhook_before || self.refetch.contains_key(id));
  }
}
