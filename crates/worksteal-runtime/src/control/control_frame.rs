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
      stream.set_read_timeout(Some(remaining))?;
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
    stream.set_write_timeout(Some(within))?;
    let mut bytes = Vec::with_capacity(line.len().saturating_add(1));
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()
  }
}
