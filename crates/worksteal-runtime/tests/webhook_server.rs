//! `LocalWebhookServer` を実ソケットで動かす（W1・W3）。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use worksteal_domain::TimestampSecs;
use worksteal_runtime::{FakeClock, LocalWebhookServer, SecretValue, WebhookDelivery, WebhookEvent, delivery_id_hash};

const GENEROUS: Duration = Duration::from_secs(10);
const SECRET: &str = "test-only-webhook-secret";
const MAX_BODY: u64 = 2048;
const NOW: TimestampSecs = TimestampSecs::new(1_800_000_000);

struct Running {
  addr: SocketAddr,
  deliveries: Receiver<WebhookDelivery>,
  server: thread::JoinHandle<()>,
}

/// 容量 4 のチャネルへ送る、1 接続だけ処理するサーバを立てる。
fn start() -> Running {
  let (sender, deliveries) = mpsc::sync_channel(4);
  let secret = SecretValue::from_string(SECRET.to_string()).expect("secret");
  let server =
    LocalWebhookServer::bind("127.0.0.1:0".parse().expect("addr"), MAX_BODY, secret, sender, FakeClock::new(NOW))
      .expect("bind");
  let addr = server.local_addr().expect("addr");
  let server = thread::spawn(move || server.serve_one().expect("serve"));
  Running { addr, deliveries, server }
}

fn sign(body: &[u8]) -> String {
  let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(SECRET.as_bytes()).expect("key");
  mac.update(body);
  let hex: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
  format!("sha256={hex}")
}

fn request(method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
  let mut raw = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n", body.len());
  for (name, value) in headers {
    raw.push_str(&format!("{name}: {value}\r\n"));
  }
  raw.push_str("\r\n");
  let mut bytes = raw.into_bytes();
  bytes.extend_from_slice(body);
  bytes
}

fn exchange(addr: SocketAddr, bytes: &[u8]) -> String {
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(GENEROUS)).expect("timeout");
  stream.write_all(bytes).expect("send");
  let mut response = Vec::new();
  stream.read_to_end(&mut response).expect("read response");
  String::from_utf8(response).expect("ascii response")
}

const PING: &[u8] = br#"{"zen":"Design for failure.","hook_id":1}"#;

fn signed_ping(signature: &str) -> Vec<u8> {
  request(
    "POST",
    "/webhook",
    &[("X-GitHub-Delivery", "d-1"), ("X-GitHub-Event", "ping"), ("X-Hub-Signature-256", signature)],
    PING,
  )
}

/// 処理を終えたサーバを回収し、チャネルに残った配送を返す。
fn finish(running: Running) -> Vec<WebhookDelivery> {
  running.server.join().expect("server");
  running.deliveries.try_iter().collect()
}

#[test]
fn a_signed_delivery_is_accepted_and_reaches_the_channel() {
  let running = start();
  let body = br#"{"action":"enqueued","repository":{"full_name":"ideo-plus/worksteal"},
    "pull_request":{"number":34,"merged":false,"updated_at":"2026-12-02T00:00:00Z"}}"#;
  let headers =
    [("X-GitHub-Delivery", "abc-1"), ("X-GitHub-Event", "pull_request"), ("X-Hub-Signature-256", &sign(body))];
  let response = exchange(running.addr, &request("POST", "/webhook", &headers, body));
  assert!(response.starts_with("HTTP/1.1 202 Accepted\r\n"), "{response:?}");
  let delivered = finish(running);
  assert_eq!(delivered.len(), 1);
  assert_eq!(delivered[0].delivery_id_hash, delivery_id_hash("abc-1"));
  assert_eq!(delivered[0].received_at, NOW);
  assert!(matches!(delivered[0].event, WebhookEvent::MergeQueue { .. }), "{:?}", delivered[0].event);
}

#[test]
fn a_bad_or_missing_signature_is_401_and_sends_nothing() {
  let mut tampered = sign(PING);
  let last = tampered.pop().expect("hex digit");
  tampered.push(if last == '0' { '1' } else { '0' });
  for bytes in [
    signed_ping(&tampered),
    request("POST", "/webhook", &[("X-GitHub-Delivery", "d-1"), ("X-GitHub-Event", "ping")], PING),
  ] {
    let running = start();
    let response = exchange(running.addr, &bytes);
    assert!(response.starts_with("HTTP/1.1 401 Unauthorized\r\n"), "{response:?}");
    assert!(response.ends_with("\r\n\r\n"), "no detail in the body: {response:?}");
    assert!(finish(running).is_empty());
  }
}

#[test]
fn malformed_headers_or_json_after_a_valid_signature_is_400() {
  let not_json = b"not json";
  let cases = [
    request("POST", "/webhook", &[("X-GitHub-Event", "ping"), ("X-Hub-Signature-256", &sign(PING))], PING),
    request(
      "POST",
      "/webhook",
      &[("X-GitHub-Delivery", "d-1"), ("X-GitHub-Event", "ping"), ("X-Hub-Signature-256", &sign(not_json))],
      not_json,
    ),
  ];
  for bytes in cases {
    let running = start();
    let response = exchange(running.addr, &bytes);
    assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"), "{response:?}");
    assert!(finish(running).is_empty());
  }
}

#[test]
fn wrong_path_is_404_and_wrong_method_is_405_with_allow() {
  let running = start();
  let response = exchange(running.addr, &request("POST", "/hooks", &[], PING));
  assert!(response.starts_with("HTTP/1.1 404 Not Found\r\n"), "{response:?}");
  assert!(finish(running).is_empty());

  let running = start();
  let response = exchange(running.addr, b"GET /webhook HTTP/1.1\r\n\r\n");
  assert!(response.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"), "{response:?}");
  assert!(response.contains("\r\nAllow: POST\r\n"), "{response:?}");
  assert!(finish(running).is_empty());

  let running = start();
  let response = exchange(running.addr, b"HEAD /webhook HTTP/1.1\r\n\r\n");
  assert!(response.starts_with("HTTP/1.1 501 Not Implemented\r\n"), "the shared parser answers first: {response:?}");
  assert!(finish(running).is_empty());
}

#[test]
fn a_full_channel_is_503() {
  let (sender, deliveries) = mpsc::sync_channel(1);
  sender
    .try_send(WebhookDelivery { delivery_id_hash: 0, received_at: NOW, event: WebhookEvent::Ignored })
    .expect("fill");
  let secret = SecretValue::from_string(SECRET.to_string()).expect("secret");
  let server =
    LocalWebhookServer::bind("127.0.0.1:0".parse().expect("addr"), MAX_BODY, secret, sender, FakeClock::new(NOW))
      .expect("bind");
  let addr = server.local_addr().expect("addr");
  let handle = thread::spawn(move || server.serve_one().expect("serve"));
  let response = exchange(addr, &signed_ping(&sign(PING)));
  handle.join().expect("server");
  assert!(response.starts_with("HTTP/1.1 503 Service Unavailable\r\n"), "{response:?}");
  let left: Vec<_> = deliveries.try_iter().collect();
  assert_eq!(left.len(), 1, "only the filler is in the channel");
  assert_eq!(left[0].delivery_id_hash, 0);
}

#[test]
fn a_body_over_the_limit_is_413_without_reading_it() {
  let running = start();
  // 本文は送らず、先頭だけを送る。サーバが本文を待たずに 413 を返して閉じることを確かめる
  // （未読の本文を残したまま閉じると Linux では RST が先に届きうるので、送らない構成にする）。
  let head = format!(
    "POST /webhook HTTP/1.1\r\nX-GitHub-Delivery: d-1\r\nX-GitHub-Event: ping\r\nX-Hub-Signature-256: {}\r\n\
     Content-Length: {}\r\n\r\n",
    sign(PING),
    MAX_BODY + 1
  );
  let response = exchange(running.addr, head.as_bytes());
  assert!(response.starts_with("HTTP/1.1 413 Content Too Large\r\n"), "{response:?}");
  assert!(finish(running).is_empty());
}

#[test]
fn a_body_at_the_limit_is_still_read() {
  let running = start();
  let mut body = br#"{"pad":""#.to_vec();
  body.resize(usize::try_from(MAX_BODY).expect("small") - 2, b'x');
  body.extend_from_slice(br#""}"#);
  assert_eq!(body.len() as u64, MAX_BODY);
  let headers = [("X-GitHub-Delivery", "d-2"), ("X-GitHub-Event", "ping"), ("X-Hub-Signature-256", &sign(&body))];
  let response = exchange(running.addr, &request("POST", "/webhook", &headers, &body));
  assert!(response.starts_with("HTTP/1.1 202 Accepted\r\n"), "{response:?}");
  assert_eq!(finish(running).len(), 1);
}

#[test]
fn debug_does_not_reveal_the_secret() {
  let (sender, _deliveries) = mpsc::sync_channel(1);
  let secret = SecretValue::from_string(SECRET.to_string()).expect("secret");
  let server =
    LocalWebhookServer::bind("127.0.0.1:0".parse().expect("addr"), MAX_BODY, secret, sender, FakeClock::new(NOW))
      .expect("bind");
  let rendered = format!("{server:?}");
  assert!(!rendered.contains(SECRET), "{rendered}");
  assert!(rendered.contains("<redacted>"));
}

#[test]
fn only_loopback_can_be_bound() {
  let (sender, _deliveries) = mpsc::sync_channel(1);
  let secret = SecretValue::from_string(SECRET.to_string()).expect("secret");
  let error =
    LocalWebhookServer::bind("0.0.0.0:0".parse().expect("addr"), MAX_BODY, secret, sender, FakeClock::new(NOW))
      .expect_err("wildcard");
  assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
}
