//! `/metrics` の受信口（Webhook と同じループバック限定の受信口を使う）。

use std::io;
use std::net::SocketAddr;

use super::PROMETHEUS_CONTENT_TYPE;
use crate::{HttpLimits, HttpResponse, LoopbackHttpListener, RequestHead};

/// `GET <path>` だけに 200 で答え、ほかの経路は 404、`POST` は 405（`Allow: GET`）にする。`GET`・`POST` 以外の
/// メソッドは受信口（`LoopbackHttpListener`）が先に 501 で返す。
#[derive(Debug)]
pub struct MetricsHttpServer {
  listener: LoopbackHttpListener,
  path: String,
}

impl MetricsHttpServer {
  /// `addr`（`127.0.0.1` か `::1`）に結び付ける。本文は受け付けない（`Content-Length` を持つ要求は 413）。
  pub fn bind(addr: SocketAddr, path: &str) -> io::Result<Self> {
    let limits = HttpLimits { max_body_bytes: 0, ..HttpLimits::default() };
    Ok(Self { listener: LoopbackHttpListener::bind(addr, limits)?, path: path.to_string() })
  }

  /// 実際に結び付いたアドレス。
  pub fn local_addr(&self) -> io::Result<SocketAddr> {
    self.listener.local_addr()
  }

  /// 接続を 1 つ受ける。`render` はループに描画を頼み、期限内に答えがなければ `None`（503）を返す。
  pub fn serve_one<F>(&self, render: F) -> io::Result<()>
  where
    F: FnOnce() -> Option<String>,
  {
    let path = self.path.as_str();
    self.listener.serve_one(
      |head: &RequestHead| admit(head, path),
      |_, _| match render() {
        | Some(text) => HttpResponse::new(200, "OK").with_body(PROMETHEUS_CONTENT_TYPE, text.into_bytes()),
        | None => HttpResponse::new(503, "Service Unavailable"),
      },
    )
  }
}

fn admit(head: &RequestHead, path: &str) -> Option<HttpResponse> {
  if head.target() != path {
    return Some(HttpResponse::new(404, "Not Found"));
  }
  (head.method() != "GET").then(|| HttpResponse::new(405, "Method Not Allowed").with_header("Allow", "GET"))
}
