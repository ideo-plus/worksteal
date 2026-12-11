//! `LoopbackHttpListener` を実ソケットで動かす。

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use worksteal_runtime::{HttpLimits, HttpResponse, LoopbackHttpListener, RequestHead};

const GENEROUS: Duration = Duration::from_secs(10);

type Served = (SocketAddr, mpsc::Receiver<Vec<u8>>, thread::JoinHandle<()>);

/// 1 接続だけ処理するサーバを立て、アドレスと「応答関数に渡った本文」の受け口を返す。
fn serve_once(limits: HttpLimits) -> Served {
  serve_routed(limits, |_| None)
}

/// `/webhook` は POST、`/metrics` は GET だけを受け付ける経路表。
fn routes(head: &RequestHead) -> Option<HttpResponse> {
  let allowed = match head.target() {
    | "/webhook" => "POST",
    | "/metrics" => "GET",
    | _ => return Some(HttpResponse::new(404, "Not Found")),
  };
  (head.method() != allowed).then(|| HttpResponse::new(405, "Method Not Allowed").with_header("Allow", allowed))
}

fn serve_routed(limits: HttpLimits, admit: fn(&RequestHead) -> Option<HttpResponse>) -> Served {
  let listener = LoopbackHttpListener::bind("127.0.0.1:0".parse().expect("addr"), limits).expect("bind");
  let addr = listener.local_addr().expect("local addr");
  let (seen_tx, seen_rx) = mpsc::channel();
  let server = thread::spawn(move || {
    listener
      .serve_one(admit, |head, body| {
        seen_tx.send(body.to_vec()).expect("record body");
        HttpResponse::new(202, "Accepted").with_body("text/plain", head.target().as_bytes().to_vec())
      })
      .expect("serve");
  });
  (addr, seen_rx, server)
}

fn exchange(addr: SocketAddr, request: &[u8]) -> String {
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(GENEROUS)).expect("timeout");
  stream.write_all(request).expect("send");
  let mut response = Vec::new();
  stream.read_to_end(&mut response).expect("read response");
  String::from_utf8(response).expect("ascii response")
}

#[test]
fn accepted_request_reaches_the_responder_with_its_body() {
  let (addr, seen, server) = serve_once(HttpLimits::default());
  let response = exchange(addr, b"POST /webhook HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello-extra");
  server.join().expect("server");
  assert_eq!(
    response,
    "HTTP/1.1 202 Accepted\r\nContent-Length: 8\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n/webhook"
  );
  assert_eq!(seen.try_recv().expect("body"), b"hello");
}

#[test]
fn rejected_heads_get_a_bare_status_and_never_reach_the_responder() {
  let cases: [(&[u8], &str); 5] = [
    (b"POST /webhook HTTP/1.1\r\n\r\n", "HTTP/1.1 411 Length Required\r\n"),
    (b"POST /webhook HTTP/1.1\r\nContent-Length: 2000000\r\n\r\n", "HTTP/1.1 413 Content Too Large\r\n"),
    (b"POST /webhook HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n", "HTTP/1.1 501 Not Implemented\r\n"),
    (b"GET /metrics HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc", "HTTP/1.1 400 Bad Request\r\n"),
    (b"GET /metrics HTTP/1.0\r\n\r\n", "HTTP/1.1 505 HTTP Version Not Supported\r\n"),
  ];
  for (request, status_line) in cases {
    let (addr, seen, server) = serve_once(HttpLimits::default());
    let response = exchange(addr, request);
    server.join().expect("server");
    assert!(response.starts_with(status_line), "{response:?}");
    assert!(
      response.ends_with("Content-Length: 0\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\n")
    );
    assert!(seen.try_recv().is_err(), "responder must not run for {status_line}");
  }
}

#[test]
fn expect_continue_is_answered_before_the_body_is_read() {
  let (addr, seen, server) = serve_once(HttpLimits::default());
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(GENEROUS)).expect("timeout");
  stream.write_all(b"POST /webhook HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 4\r\n\r\n").expect("head");
  let mut interim = [0u8; 25];
  stream.read_exact(&mut interim).expect("interim response");
  assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
  stream.write_all(b"ping").expect("body");
  let mut rest = String::new();
  stream.read_to_string(&mut rest).expect("final response");
  server.join().expect("server");
  assert!(rest.starts_with("HTTP/1.1 202 Accepted\r\n"), "{rest:?}");
  assert_eq!(seen.try_recv().expect("body"), b"ping");
}

#[test]
fn a_body_cut_short_is_closed_without_a_response() {
  let (addr, seen, server) = serve_once(HttpLimits::default());
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(GENEROUS)).expect("timeout");
  stream.write_all(b"POST /webhook HTTP/1.1\r\nContent-Length: 10\r\n\r\nabc").expect("partial");
  stream.shutdown(Shutdown::Write).expect("half close");
  let mut response = Vec::new();
  stream.read_to_end(&mut response).expect("read");
  server.join().expect("server");
  assert!(response.is_empty());
  assert!(seen.try_recv().is_err());
}

#[test]
fn a_slow_client_is_dropped_at_the_connection_deadline() {
  let limits = HttpLimits { connection_deadline: Duration::from_millis(300), ..HttpLimits::default() };
  let (addr, seen, server) = serve_once(limits);
  let started = Instant::now();
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(GENEROUS)).expect("timeout");
  stream.write_all(b"POST /webhook HTTP/1.1\r\n").expect("partial head");
  let mut response = Vec::new();
  let _ = stream.read_to_end(&mut response);
  server.join().expect("server");
  assert!(response.is_empty());
  assert!(started.elapsed() < GENEROUS);
  assert!(seen.try_recv().is_err());
}

#[test]
fn admit_answers_404_and_405_before_continue_and_without_reading_the_body() {
  let cases: [(&[u8], &str); 3] = [
    (
      b"POST /metrics HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 1048576\r\n\r\n",
      "HTTP/1.1 405 Method Not Allowed\r\n",
    ),
    (b"POST /unknown HTTP/1.1\r\nContent-Length: 5\r\n\r\n", "HTTP/1.1 404 Not Found\r\n"),
    (b"GET /webhook HTTP/1.1\r\n\r\n", "HTTP/1.1 405 Method Not Allowed\r\n"),
  ];
  for (head, status_line) in cases {
    let (addr, seen, server) = serve_routed(HttpLimits::default(), routes);
    let started = Instant::now();
    let response = exchange(addr, head);
    server.join().expect("server");
    assert!(response.starts_with(status_line), "{response:?}");
    assert!(!response.contains("100 Continue"), "{response:?}");
    assert!(started.elapsed() < Duration::from_secs(2), "the body must not be awaited");
    assert!(seen.try_recv().is_err(), "responder must not run for {status_line}");
  }
}

#[test]
fn method_mismatch_names_the_allowed_method() {
  let (addr, _seen, server) = serve_routed(HttpLimits::default(), routes);
  let response = exchange(addr, b"GET /webhook HTTP/1.1\r\n\r\n");
  server.join().expect("server");
  assert!(response.contains("\r\nAllow: POST\r\n"), "{response:?}");
}

#[test]
fn admitted_requests_still_reach_the_responder() {
  let (addr, seen, server) = serve_routed(HttpLimits::default(), routes);
  let response = exchange(addr, b"POST /webhook HTTP/1.1\r\nContent-Length: 2\r\n\r\nok");
  server.join().expect("server");
  assert!(response.starts_with("HTTP/1.1 202 Accepted\r\n"), "{response:?}");
  assert_eq!(seen.try_recv().expect("body"), b"ok");
}

#[test]
fn a_rejection_is_delivered_even_when_unread_body_bytes_are_pending() {
  let (addr, seen, server) = serve_once(HttpLimits::default());
  let mut request = b"POST /webhook HTTP/1.1\r\nContent-Length: 2000000\r\n\r\n".to_vec();
  request.extend_from_slice(&[b'x'; 32 * 1024]);
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(GENEROUS)).expect("timeout");
  stream.write_all(&request).expect("send");
  let mut response = Vec::new();
  let read = stream.read_to_end(&mut response);
  server.join().expect("server");
  assert!(read.is_ok(), "connection must close without a reset: {read:?}");
  assert!(response.starts_with(b"HTTP/1.1 413 Content Too Large\r\n"), "{:?}", String::from_utf8_lossy(&response));
  assert!(seen.try_recv().is_err());
}

#[test]
fn a_success_is_delivered_even_when_unread_request_bytes_are_pending() {
  let (addr, seen, server) = serve_once(HttpLimits::default());
  let mut request = b"POST /webhook HTTP/1.1\r\nContent-Length: 2\r\n\r\nok".to_vec();
  request.extend_from_slice(&[b'x'; 32 * 1024]);
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(GENEROUS)).expect("timeout");
  stream.write_all(&request).expect("send");
  let mut response = Vec::new();
  let read = stream.read_to_end(&mut response);
  server.join().expect("server");
  assert!(read.is_ok(), "connection must close without a reset: {read:?}");
  assert!(response.starts_with(b"HTTP/1.1 202 Accepted\r\n"), "{:?}", String::from_utf8_lossy(&response));
  assert_eq!(seen.try_recv().expect("body"), b"ok");
}

#[test]
fn the_responder_is_not_called_once_the_connection_deadline_has_passed() {
  let limits = HttpLimits { connection_deadline: Duration::from_millis(200), ..HttpLimits::default() };
  let listener = LoopbackHttpListener::bind("127.0.0.1:0".parse().expect("addr"), limits).expect("bind");
  let addr = listener.local_addr().expect("local addr");
  let (seen_tx, seen_rx) = mpsc::channel();
  let server = thread::spawn(move || {
    let slow_admit = |_: &RequestHead| {
      thread::sleep(Duration::from_millis(400));
      None
    };
    listener
      .serve_one(slow_admit, |_, body| {
        seen_tx.send(body.to_vec()).expect("record body");
        HttpResponse::new(202, "Accepted")
      })
      .expect("serve");
  });
  let response = exchange(addr, b"POST /webhook HTTP/1.1\r\nContent-Length: 2\r\n\r\nok");
  server.join().expect("server");
  assert!(response.is_empty(), "{response:?}");
  assert!(seen_rx.try_recv().is_err(), "responder must not run after the deadline");
}

#[test]
fn binds_only_to_the_loopback_literals() {
  for addr in ["0.0.0.0:0", "127.0.0.2:0", "[::]:0"] {
    let error = LoopbackHttpListener::bind(addr.parse().expect("addr"), HttpLimits::default()).expect_err(addr);
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
  }
  assert!(LoopbackHttpListener::bind("127.0.0.1:0".parse().expect("addr"), HttpLimits::default()).is_ok());
}
