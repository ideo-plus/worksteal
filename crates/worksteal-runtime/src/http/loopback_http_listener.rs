//! ループバック限定・逐次 1 接続の HTTP/1.1 受信口。

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use super::{HeadParse, HttpLimits, HttpResponse, RequestHead, parse_head};

const READ_CHUNK: usize = 4 * 1024;
const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";
/// 応答の後に、未読の要求を読み捨てる時間と量の上限（閉じたときの RST で応答が消えるのを避ける）。
const DRAIN_WINDOW: Duration = Duration::from_millis(200);
const DRAIN_LIMIT: usize = 64 * 1024;

/// `127.0.0.1` か `::1` にだけ結び付く HTTP/1.1 の受信口。
///
/// 1 接続ずつ逐次に処理し、共有状態を持たない。各接続には総期限（`HttpLimits::connection_deadline`）があり、
/// 読み書きのたびに残り時間をタイムアウトに入れ直す。期限切れ・本文が `Content-Length` に届く前の切断では
/// 応答せずに閉じる。先頭の検査で拒否したらステータスだけの応答を返して閉じる（本文は読まない）。
/// 先頭の検査を通った要求は、本文を読む前に `admit`（経路とメソッドの判定）に渡し、拒否の応答（404・405 など）を
/// 返されたらそれを送って閉じる。本文を読み終えた時点で期限を過ぎていたら `respond` を呼ばずに閉じる。
/// どの応答の後も書き込み側を閉じ、短い期限と上限の範囲で未読の要求（パイプライン化された次の要求や
/// `Content-Length` を超えた余剰を含む）を読み捨ててから閉じる。
/// `Expect: 100-continue` には、`admit` を通った後で `100 Continue` を返してから本文を読む。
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

  /// 接続を 1 つ受け付けて処理する。先頭の検査を通った要求を本文の受信前に `admit` に渡し、`None`（受理）なら
  /// 本文を読んで `respond` に渡し、その応答を返して閉じる。`Some` なら本文を読まずにその応答を返して閉じる。
  /// 受け付け自体の失敗だけを `Err` で返し、接続ごとの失敗（期限切れ・切断・拒否）は `Ok` で返す。
  pub fn serve_one<A, F>(&self, admit: A, respond: F) -> io::Result<()>
  where
    A: FnOnce(&RequestHead) -> Option<HttpResponse>,
    F: FnOnce(&RequestHead, &[u8]) -> HttpResponse,
  {
    self.serve_one_reporting(admit, respond).map(|_| ())
  }

  /// `serve_one` と同じ処理をし、返した応答のステータス（応答せずに閉じたら `None`）を返す（メトリクス用）。
  pub fn serve_one_reporting<A, F>(&self, admit: A, respond: F) -> io::Result<Option<u16>>
  where
    A: FnOnce(&RequestHead) -> Option<HttpResponse>,
    F: FnOnce(&RequestHead, &[u8]) -> HttpResponse,
  {
    let (stream, _) = self.socket.accept()?;
    Ok(serve_connection(stream, &self.limits, admit, respond))
  }
}

fn serve_connection<A, F>(mut stream: TcpStream, limits: &HttpLimits, admit: A, respond: F) -> Option<u16>
where
  A: FnOnce(&RequestHead) -> Option<HttpResponse>,
  F: FnOnce(&RequestHead, &[u8]) -> HttpResponse,
{
  let start = Instant::now();
  let deadline = start.checked_add(limits.connection_deadline).unwrap_or(start);
  let (head, body_offset, buffer) = match read_head(&mut stream, limits, deadline) {
    | HeadRead::Complete { head, body_offset, buffer } => (head, body_offset, buffer),
    | HeadRead::Rejected(response) => return reply_and_close(&mut stream, &response, deadline),
    | HeadRead::Abandoned => return None,
  };
  if let Some(response) = admit(&head) {
    return reply_and_close(&mut stream, &response, deadline);
  }
  let body_len = usize::try_from(head.content_length().unwrap_or(0)).ok()?;
  let body_end = body_offset.saturating_add(body_len);
  if head.expect_continue() && buffer.len() < body_end && !send(&mut stream, CONTINUE, deadline) {
    return None;
  }
  let body = read_body(&mut stream, buffer, body_offset, body_end, deadline)?;
  remaining_until(deadline)?;
  let response = respond(&head, &body);
  reply_and_close(&mut stream, &response, deadline)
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

/// 応答を返し、書き込み側を閉じてから、未読の要求を期限と上限の範囲で読み捨てる。送れたら応答のステータスを返す。
fn reply_and_close(stream: &mut TcpStream, response: &HttpResponse, deadline: Instant) -> Option<u16> {
  if !send(stream, &response.to_bytes(), deadline) {
    return None;
  }
  let status = Some(response.status());
  if stream.shutdown(Shutdown::Write).is_err() {
    return status;
  }
  let drain_deadline = Instant::now().checked_add(DRAIN_WINDOW).map_or(deadline, |window| window.min(deadline));
  let mut chunk = [0u8; READ_CHUNK];
  let mut drained = 0usize;
  while drained < DRAIN_LIMIT {
    let Some(read) = read_some(stream, &mut chunk, drain_deadline) else { return status };
    drained = drained.saturating_add(read);
  }
  status
}

/// 残り時間をタイムアウトにして 1 回読む（割り込みは読み直す）。期限切れ・切断・失敗は `None`。
fn read_some(stream: &mut TcpStream, chunk: &mut [u8], deadline: Instant) -> Option<usize> {
  loop {
    let remaining = remaining_until(deadline)?;
    stream.set_read_timeout(Some(remaining)).ok()?;
    match stream.read(chunk) {
      | Ok(0) => return None,
      | Ok(read) => return Some(read),
      | Err(error) if error.kind() == io::ErrorKind::Interrupted => {},
      | Err(_) => return None,
    }
  }
}

/// 書き込みのたびに残り時間をタイムアウトに入れ直して全部書く（割り込みは書き直す）。書けたら `true`。
fn send(stream: &mut TcpStream, bytes: &[u8], deadline: Instant) -> bool {
  let mut rest = bytes;
  while !rest.is_empty() {
    let Some(remaining) = remaining_until(deadline) else { return false };
    if stream.set_write_timeout(Some(remaining)).is_err() {
      return false;
    }
    match stream.write(rest) {
      | Ok(0) => return false,
      | Ok(written) => rest = rest.get(written..).unwrap_or_default(),
      | Err(error) if error.kind() == io::ErrorKind::Interrupted => {},
      | Err(_) => return false,
    }
  }
  stream.flush().is_ok()
}

fn remaining_until(deadline: Instant) -> Option<Duration> {
  let remaining = deadline.saturating_duration_since(Instant::now());
  (!remaining.is_zero()).then_some(remaining)
}
