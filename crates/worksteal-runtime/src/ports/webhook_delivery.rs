//! 署名検証を通った Webhook 配送 1 件。

use worksteal_domain::TimestampSecs;

use super::WebhookEvent;

/// 署名検証を通った Webhook 配送。Webhook はポートではなくイベントループへの入力源である。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDelivery {
  /// `X-GitHub-Delivery` の SHA-256 先頭 8 バイト（ビッグエンディアン）。再起動をまたぐ重複排除に使う。
  pub delivery_id_hash: u64,
  /// 受信時刻。
  pub received_at: TimestampSecs,
  /// 出来事。
  pub event: WebhookEvent,
}
