//! プロセス内の計数（再起動で 0 に戻る Prometheus の counter の規約どおり）。

/// 核が数える出来事。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeCounters {
  /// 設定の再読込の失敗（`worksteal_config_reload_failures_total`）。
  pub config_reload_failures: u64,
  /// 新規に受理した Webhook の配送（重複・対象外を除く）。
  pub accepted_webhooks: u64,
  /// 重複した Webhook の配送。
  pub duplicate_webhooks: u64,
  /// 処理の対象外として記録だけした Webhook の配送。
  pub ignored_webhooks: u64,
  /// 旧世代として拒否した報告・検証。
  pub stale_epoch_rejections: u64,
  /// 配送をあきらめた Outbox 行（`worksteal_outbox_dead_total`）。
  pub outbox_dead_letters: u64,
  /// `Unknown` だった Orca の状態の標本。
  pub unknown_status_samples: u64,
  /// 今のリースと世代が違うため捨てたワーカーの標本（RR37-003）。
  pub stale_samples: u64,
}
