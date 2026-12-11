//! `LoopbackHttpListener` を実ソケットで動かす。

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use worksteal_runtime::{HttpLimits, HttpResponse, LoopbackHttpListener};

const GENEROUS: Duration = Duration::from_secs(10);

/// 1 接続だけ処理するサーバを立て、アドレスと「応答関数に渡った本文」の受け口を返す。
fn serve_once(limits: HttpLimits) -> (SocketAddr, mpsc::Receiver<Vec<u8>>, thread::JoinHandle<()>) {
  let listener = LoopbackHttpListener::bind("127.0.0.1:0".parse().expect("addr"), limits).expect("bind");
  let addr = listener.local_addr().expect("local addr");
  let (seen_tx, seen_rx) = mpsc::channel();
  let server = thread::spawn(move || {
    listener
      .serve_one(|head, body| {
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
fn binds_only_to_the_loopback_literals() {
  for addr in ["0.0.0.0:0", "127.0.0.2:0", "[::]:0"] {
    let error = LoopbackHttpListener::bind(addr.parse().expect("addr"), HttpLimits::default()).expect_err(addr);
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
  }
  assert!(LoopbackHttpListener::bind("127.0.0.1:0".parse().expect("addr"), HttpLimits::default()).is_ok());
}
