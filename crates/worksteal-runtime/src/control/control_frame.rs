//! 1 接続 1 要求の行の読み書き（UTF-8 の JSON 1 行、`\n` 終端、64 KiB まで、期限つき）。

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const CHUNK: usize = 4 * 1024;

/// 行の読み書きの規約。
#[derive(Debug, Clone, Copy)]
pub struct ControlFrame;

impl ControlFrame {
  /// 1 行の上限（改行を含む）。
  pub const MAX_BYTES: usize = 64 * 1024;
  /// 要求の読み取り期限。
  pub const READ_DEADLINE: Duration = Duration::from_secs(5);
  /// ループの応答待ち期限。
  pub const REPLY_DEADLINE: Duration = Duration::from_secs(10);

  /// `\n` までを読み、改行を除いた中身を返す。期限切れは `TimedOut`、上限超過は `InvalidData`、
  /// 改行の前の切断は `UnexpectedEof`。
  pub fn read_line(stream: &mut UnixStream, within: Duration) -> io::Result<Vec<u8>> {
    let deadline = Instant::now().checked_add(within).unwrap_or_else(Instant::now);
    let mut line = Vec::new();
    let mut chunk = [0u8; CHUNK];
    loop {
      let remaining = deadline.saturating_duration_since(Instant::now());
      if remaining.is_zero() {
        return Err(io::Error::from(io::ErrorKind::TimedOut));
      }
      set_timeout(stream.set_read_timeout(Some(remaining)))?;
      let read = match stream.read(&mut chunk) {
        | Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
        | Ok(read) => read,
        | Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
        | Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
          return Err(io::Error::from(io::ErrorKind::TimedOut));
        },
        | Err(error) => return Err(error),
      };
      let received = chunk.get(..read).unwrap_or_default();
      if let Some(end) = received.iter().position(|b| *b == b'\n') {
        line.extend_from_slice(received.get(..end).unwrap_or_default());
        return if line.len() < Self::MAX_BYTES { Ok(line) } else { Err(io::Error::from(io::ErrorKind::InvalidData)) };
      }
      line.extend_from_slice(received);
      if line.len() >= Self::MAX_BYTES {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
      }
    }
  }

  /// 1 行（改行を足す）を期限内に書く。
  pub fn write_line(stream: &mut UnixStream, line: &str, within: Duration) -> io::Result<()> {
    set_timeout(stream.set_write_timeout(Some(within)))?;
    let mut bytes = Vec::with_capacity(line.len().saturating_add(1));
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()
  }
}

/// macOS は、相手がすでに閉じたソケットへの期限の設定（`setsockopt`）を `EINVAL` で断る。そのときは読み書きが
/// 塞がらない（残りの応答を読むか、すぐに EOF・EPIPE になる）ので、期限なしで続ける。デーモンが応答を書いて閉じた
/// 後にクライアントが読み始める並びで、正しい応答を「破損」と誤って拒否しないため。
fn set_timeout(result: io::Result<()>) -> io::Result<()> {
  match result {
    | Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(()),
    | other => other,
  }
}

#[cfg(test)]
mod tests {
  use std::io::Write;
  use std::os::unix::net::UnixStream;
  use std::thread;
  use std::time::Duration;

  use super::ControlFrame;

  fn read_after_sending(bytes: Vec<u8>) -> std::io::Result<Vec<u8>> {
    let (mut writer, mut reader) = UnixStream::pair().expect("pair");
    let sender = thread::spawn(move || {
      let _ = writer.write_all(&bytes);
    });
    let line = ControlFrame::read_line(&mut reader, Duration::from_secs(5));
    drop(reader);
    sender.join().expect("sender");
    line
  }

  #[test]
  fn a_line_up_to_64_kib_including_the_newline_is_read_and_a_longer_one_is_refused() {
    let mut fits = vec![b'a'; ControlFrame::MAX_BYTES - 1];
    fits.push(b'\n');
    assert_eq!(read_after_sending(fits).expect("fits").len(), ControlFrame::MAX_BYTES - 1);
    let mut over = vec![b'a'; ControlFrame::MAX_BYTES];
    over.push(b'\n');
    assert_eq!(read_after_sending(over).map_err(|e| e.kind()).err(), Some(std::io::ErrorKind::InvalidData));
    assert_eq!(ControlFrame::MAX_BYTES, 65_536);
  }

  #[test]
  fn a_short_line_is_returned_without_its_newline_and_eof_before_it_is_reported() {
    assert_eq!(read_after_sending(b"{}\nrest".to_vec()).expect("line"), b"{}");
    let eof = read_after_sending(b"{}".to_vec()).map_err(|e| e.kind());
    assert_eq!(eof.err(), Some(std::io::ErrorKind::UnexpectedEof));
  }
}
