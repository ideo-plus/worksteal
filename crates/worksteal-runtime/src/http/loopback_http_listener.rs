//! ループバック限定・逐次 1 接続の HTTP/1.1 受信口。

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use super::{HeadParse, HttpLimits, HttpResponse, RequestHead, parse_head};

const READ_CHUNK: usize = 4 * 1024;
const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";

/// `127.0.0.1` か `::1` にだけ結び付く HTTP/1.1 の受信口。
///
/// 1 接続ずつ逐次に処理し、共有状態を持たない。各接続には総期限（`HttpLimits::connection_deadline`）があり、
/// 読み書きのたびに残り時間をタイムアウトに入れ直す。期限切れ・本文が `Content-Length` に届く前の切断では
/// 応答せずに閉じる。先頭の検査で拒否したらステータスだけの応答を返して閉じる（本文は読まない）。
/// `Expect: 100-continue` には、先頭の検査を通った後で `100 Continue` を返してから本文を読む。
#[derive(Debug)]
pub struct LoopbackHttpListener {
  socket: TcpListener,
  limits: HttpLimits,
}

/// 先頭の読み取り結果。
enum HeadRead {
  Complete { head: RequestHead, body_offset: usize, buffer: Vec<u8> },
  Rejected(HttpResponse),
  Abandoned,
}

impl LoopbackHttpListener {
  /// `addr` に結び付ける。IP が `127.0.0.1` か `::1` でなければ `InvalidInput` で失敗する。
  pub fn bind(addr: SocketAddr, limits: HttpLimits) -> io::Result<Self> {
    if !matches!(addr.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST) | IpAddr::V6(Ipv6Addr::LOCALHOST)) {
      return Err(io::Error::new(io::ErrorKind::InvalidInput, "only 127.0.0.1 or ::1 may be bound"));
    }
    Ok(Self { socket: TcpListener::bind(addr)?, limits })
  }

  /// 実際に結び付いたアドレス（ポート 0 で結び付けたときの確認用）。
  pub fn local_addr(&self) -> io::Result<SocketAddr> {
    self.socket.local_addr()
  }

  /// 接続を 1 つ受け付けて処理する。検査を通った要求だけを `respond` に渡し、その応答を返して閉じる。
  /// 受け付け自体の失敗だけを `Err` で返し、接続ごとの失敗（期限切れ・切断・拒否）は `Ok` で返す。
  pub fn serve_one<F>(&self, respond: F) -> io::Result<()>
  where
    F: FnOnce(&RequestHead, &[u8]) -> HttpResponse,
  {
    let (stream, _) = self.socket.accept()?;
    serve_connection(stream, &self.limits, respond);
    Ok(())
  }
}

fn serve_connection<F>(mut stream: TcpStream, limits: &HttpLimits, respond: F)
where
  F: FnOnce(&RequestHead, &[u8]) -> HttpResponse,
{
  let start = Instant::now();
  let deadline = start.checked_add(limits.connection_deadline).unwrap_or(start);
  let (head, body_offset, buffer) = match read_head(&mut stream, limits, deadline) {
    | HeadRead::Complete { head, body_offset, buffer } => (head, body_offset, buffer),
    | HeadRead::Rejected(response) => {
      send(&mut stream, &response.to_bytes(), deadline);
      return;
    },
    | HeadRead::Abandoned => return,
  };
  let Ok(body_len) = usize::try_from(head.content_length().unwrap_or(0)) else { return };
  let body_end = body_offset.saturating_add(body_len);
  if head.expect_continue() && buffer.len() < body_end && !send(&mut stream, CONTINUE, deadline) {
    return;
  }
  let Some(body) = read_body(&mut stream, buffer, body_offset, body_end, deadline) else { return };
  let response = respond(&head, &body);
  send(&mut stream, &response.to_bytes(), deadline);
}

fn read_head(stream: &mut TcpStream, limits: &HttpLimits, deadline: Instant) -> HeadRead {
  let mut buffer = Vec::new();
  let mut chunk = [0u8; READ_CHUNK];
  loop {
    match parse_head(&buffer, limits) {
      | HeadParse::Complete { head, body_offset } => return HeadRead::Complete { head, body_offset, buffer },
      | HeadParse::Rejected(reject) => return HeadRead::Rejected(HttpResponse::from_reject(reject)),
      | HeadParse::Incomplete => {},
    }
    let Some(read) = read_some(stream, &mut chunk, deadline) else { return HeadRead::Abandoned };
    buffer.extend_from_slice(chunk.get(..read).unwrap_or_default());
  }
}

fn read_body(
  stream: &mut TcpStream,
  mut buffer: Vec<u8>,
  body_offset: usize,
  body_end: usize,
  deadline: Instant,
) -> Option<Vec<u8>> {
  let mut chunk = [0u8; READ_CHUNK];
  while buffer.len() < body_end {
    let read = read_some(stream, &mut chunk, deadline)?;
    buffer.extend_from_slice(chunk.get(..read).unwrap_or_default());
  }
  buffer.truncate(body_end);
  Some(buffer.split_off(body_offset.min(body_end)))
}

/// 残り時間をタイムアウトにして 1 回読む。期限切れ・切断・失敗は `None`。
fn read_some(stream: &mut TcpStream, chunk: &mut [u8], deadline: Instant) -> Option<usize> {
  let remaining = remaining_until(deadline)?;
  stream.set_read_timeout(Some(remaining)).ok()?;
  match stream.read(chunk) {
    | Ok(0) | Err(_) => None,
    | Ok(read) => Some(read),
  }
}

/// 残り時間をタイムアウトにして全部書く。書けたら `true`。
fn send(stream: &mut TcpStream, bytes: &[u8], deadline: Instant) -> bool {
  let Some(remaining) = remaining_until(deadline) else { return false };
  stream.set_write_timeout(Some(remaining)).is_ok() && stream.write_all(bytes).and_then(|()| stream.flush()).is_ok()
}

fn remaining_until(deadline: Instant) -> Option<Duration> {
  let remaining = deadline.saturating_duration_since(Instant::now());
  (!remaining.is_zero()).then_some(remaining)
}
