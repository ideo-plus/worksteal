//! ループバック限定の GitHub Webhook 受信口。

use core::fmt;
use std::io;
use std::net::SocketAddr;
use std::sync::mpsc::{SyncSender, TrySendError};

use super::{classify_webhook, verify_github_signature};
use crate::{ClockPort, HttpLimits, HttpResponse, LoopbackHttpListener, RequestHead, SecretValue, WebhookDelivery};

const WEBHOOK_PATH: &str = "/webhook";

/// `POST /webhook` だけを受け付け、検証した配送をイベントループへの有界チャネルに送る受信口。
///
/// 判定の順序：
/// 1. 本文を読む前（`100 Continue` の前）に、経路の不一致を 404、`GET` を 405（`Allow: POST`）にする。
///    `GET`・`POST` 以外のメソッド（`HEAD` など）の 501 や、本文の上限超過（413）などの先頭の検査は
///    [`LoopbackHttpListener`] が先に行う。
/// 2. 本文を読んだ後、署名の欠落・重複・不一致を 401 にする。
/// 3. 配送 ID・イベント名のヘッダや JSON が崩れていれば 400 にする。
/// 4. `try_send` に成功したら 202、チャネルが満杯（または受け手がいない）なら 503 にする。
///
/// 401・400・503 ではチャネルに何も送らない。応答の本文には理由を入れない。
pub struct LocalWebhookServer<C> {
  listener: LoopbackHttpListener,
  secret: SecretValue,
  sender: SyncSender<WebhookDelivery>,
  clock: C,
}

impl<C> LocalWebhookServer<C> {
  /// 受け付ける経路。
  pub const PATH: &'static str = WEBHOOK_PATH;
}

impl<C: ClockPort> LocalWebhookServer<C> {
  /// `addr`（`127.0.0.1` か `::1`）に結び付ける。`max_body_bytes` を超える本文は読まずに 413 にする。
  pub fn bind(
    addr: SocketAddr,
    max_body_bytes: u64,
    secret: SecretValue,
    sender: SyncSender<WebhookDelivery>,
    clock: C,
  ) -> io::Result<Self> {
    let limits = HttpLimits { max_body_bytes, ..HttpLimits::default() };
    Ok(Self { listener: LoopbackHttpListener::bind(addr, limits)?, secret, sender, clock })
  }

  /// 実際に結び付いたアドレス。
  pub fn local_addr(&self) -> io::Result<SocketAddr> {
    self.listener.local_addr()
  }

  /// 接続を 1 つ受け付けて処理する。受け付け自体の失敗だけを `Err` で返す。
  pub fn serve_one(&self) -> io::Result<()> {
    self.serve_one_reporting().map(|_| ())
  }

  /// `serve_one` と同じ処理をし、返した応答のステータス（応答せずに閉じたら `None`）を返す（メトリクス用）。
  pub fn serve_one_reporting(&self) -> io::Result<Option<u16>> {
    self.listener.serve_one_reporting(admit, |head, body| self.respond(head, body))
  }

  fn respond(&self, head: &RequestHead, body: &[u8]) -> HttpResponse {
    if !verify_github_signature(head, body, &self.secret) {
      return HttpResponse::new(401, "Unauthorized");
    }
    let Some(delivery) = classify_webhook(head, body, self.clock.now_secs()) else {
      return HttpResponse::new(400, "Bad Request");
    };
    match self.sender.try_send(delivery) {
      | Ok(()) => HttpResponse::new(202, "Accepted"),
      | Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => HttpResponse::new(503, "Service Unavailable"),
    }
  }
}

fn admit(head: &RequestHead) -> Option<HttpResponse> {
  if head.target() != WEBHOOK_PATH {
    return Some(HttpResponse::new(404, "Not Found"));
  }
  (head.method() != "POST").then(|| HttpResponse::new(405, "Method Not Allowed").with_header("Allow", "POST"))
}

impl<C> fmt::Debug for LocalWebhookServer<C> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("LocalWebhookServer")
      .field("listener", &self.listener)
      .field("secret", &"<redacted>")
      .field("sender", &self.sender)
      .finish_non_exhaustive()
  }
}
