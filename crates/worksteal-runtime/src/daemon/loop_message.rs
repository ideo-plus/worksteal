//! 受信口・シグナルのスレッドから単一イベントループへの通知（スレッド間は `mpsc` と原子変数だけ）。

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

use super::ShutdownPlan;
use crate::{ControlRequest, ControlResponse, WebhookDelivery};

const OPEN: u8 = 0;
const CLAIMED: u8 = 1;
const ABANDONED: u8 = 2;

/// 制御要求の受け渡しの札。受信口は期限まで応答を待ち、過ぎたら札を放棄して `Timeout` を返す。ループは取り出した
/// ときに札を着手にする。先に取った側が決めるので、`Timeout` を返した要求は核へ通らない（REV46-003）。
#[derive(Debug, Clone)]
pub struct ControlTicket {
  deadline: Instant,
  state: Arc<AtomicU8>,
}

impl ControlTicket {
  /// 今から `within` の期限の札。
  pub fn new(within: Duration) -> Self {
    let now = Instant::now();
    Self { deadline: now.checked_add(within).unwrap_or(now), state: Arc::new(AtomicU8::new(OPEN)) }
  }

  /// 期限までの残り（過ぎていれば 0）。
  pub fn remaining(&self) -> Duration {
    self.deadline.saturating_duration_since(Instant::now())
  }

  /// ループ側：期限内で、まだ放棄されていなければ着手にして真を返す。偽なら要求を捨てる。
  pub fn claim(&self) -> bool {
    Instant::now() <= self.deadline && self.swap_open(CLAIMED)
  }

  /// 受信口側：まだ着手されていなければ放棄にして真を返す。偽ならループが着手済みなので応答を待つ。
  pub fn abandon(&self) -> bool {
    self.swap_open(ABANDONED)
  }

  fn swap_open(&self, to: u8) -> bool {
    self.state.compare_exchange(OPEN, to, Ordering::AcqRel, Ordering::Acquire).is_ok()
  }
}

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
  /// シグナルを受けた（`SIGHUP` などの名前。ログに出すだけ）。
  SignalReceived(&'static str),
  /// `SIGHUP`。
  Reload,
  /// `SIGTERM`・`SIGINT`（`foreground` のとき）。停止の期限は受けた時刻から数える。
  Shutdown(ShutdownPlan),
}
