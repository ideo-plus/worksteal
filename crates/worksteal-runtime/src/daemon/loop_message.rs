//! 受信口・シグナルのスレッドから単一イベントループへの通知（スレッド間は `mpsc`・原子変数・一度だけ書く
//! `OnceLock`（`ShutdownSignal`）だけ）。

use std::sync::mpsc::SyncSender;

use super::{ControlTicket, ShutdownPlan};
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
    /// 受信口側の期限と着手・放棄の札。
    ticket: ControlTicket,
  },
  /// `/metrics` の描画。
  Metrics {
    /// 描いたテキストの送り先。
    reply: SyncSender<String>,
  },
  /// 署名検証を通った Webhook。
  Webhook(WebhookDelivery),
  /// Webhook の受付結果（`worksteal_webhook_requests_total` の `result`。核が数える `accepted` 等を除く）。
  WebhookResult(&'static str),
  /// 受信口が受け付けに失敗し始めた（受信口の名前）。
  ListenerFailed(&'static str),
  /// シグナルを受けた（`SIGHUP` などの名前。ログに出し、ループを起こす。再読込の保留は `ShutdownSignal` で渡す）。
  SignalReceived(&'static str),
  /// `SIGTERM`・`SIGINT`（`foreground` のとき）。停止の期限は受けた時刻から数える。
  Shutdown(ShutdownPlan),
}
