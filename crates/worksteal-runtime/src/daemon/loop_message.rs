//! 受信口・シグナルのスレッドから単一イベントループへの通知（スレッド間は `mpsc` だけ）。

use std::sync::mpsc::SyncSender;

use crate::{ControlRequest, ControlResponse, WebhookDelivery};

/// ループへの入力。応答の要るものは、送り手が待つ容量 1 のチャネル（`ReplyTo`）を添える。
#[derive(Debug)]
pub enum LoopMessage {
  /// 制御ソケットの要求。
  Control {
    /// 要求。
    request: ControlRequest,
    /// 応答の送り先。
    reply: SyncSender<ControlResponse>,
  },
  /// `/metrics` の描画。
  Metrics {
    /// 描いたテキストの送り先。
    reply: SyncSender<String>,
  },
  /// 署名検証を通った Webhook。
  Webhook(WebhookDelivery),
  /// Webhook の受付結果（`worksteal_webhook_requests_total` の `result`）。
  WebhookResult(&'static str),
  /// `SIGHUP`。
  Reload,
  /// `SIGTERM`・`SIGINT`。
  Shutdown,
}
