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
      set_timeout(remaining, |timeout| stream.set_read_timeout(timeout))?;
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
    set_timeout(within, |timeout| stream.set_write_timeout(timeout))?;
    let mut bytes = Vec::with_capacity(line.len().saturating_add(1));
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()
  }
}

/// 期限を設定する。0 の期限は std が期限なしと区別できないので、設定する前に `InvalidInput` で断る（期限なしで
/// 黙って塞がらないため。REV47-010）。
///
/// macOS は、相手がすでに閉じたソケットへの期限の設定（`setsockopt`）を `EINVAL` で断る。そのときは読み書きが
/// 塞がらない（残りの応答を読むか、すぐに EOF・EPIPE になる）ので、期限なしで続ける。デーモンが応答を書いて閉じた
/// 後にクライアントが読み始める並びで、正しい応答を「破損」と誤って拒否しないため。ほかの OS・ほかの原因の
/// 失敗はそのまま返す。
fn set_timeout(within: Duration, apply: impl FnOnce(Option<Duration>) -> io::Result<()>) -> io::Result<()> {
  if within.is_zero() {
    return Err(io::Error::from(io::ErrorKind::InvalidInput));
  }
  match apply(Some(within)) {
    | Err(error) if refused_after_peer_closed(&error) => Ok(()),
    | other => other,
  }
}

/// macOS の `EINVAL`（22）だけを、相手が閉じた後の期限の設定の失敗とみなす。
#[cfg(target_os = "macos")]
fn refused_after_peer_closed(error: &io::Error) -> bool {
  error.raw_os_error() == Some(22)
}

#[cfg(not(target_os = "macos"))]
fn refused_after_peer_closed(_error: &io::Error) -> bool {
  false
}

#[cfg(test)]
mod tests {
  use std::io::Write;
  use std::os::unix::net::UnixStream;
  use std::thread;
  use std::time::Duration;

  use super::ControlFrame;

  /// `parts` を順に書く（間を少し空けるので、受け手の読み取りの区切りがずれる）。
  fn read_after_sending(parts: Vec<Vec<u8>>) -> std::io::Result<Vec<u8>> {
    let (mut writer, mut reader) = UnixStream::pair().expect("pair");
    let sender = thread::spawn(move || {
      for part in parts {
        let _ = writer.write_all(&part);
        thread::sleep(Duration::from_millis(50));
      }
    });
    let line = ControlFrame::read_line(&mut reader, Duration::from_secs(5));
    drop(reader);
    sender.join().expect("sender");
    line
  }

  #[test]
  fn a_line_up_to_64_kib_including_the_newline_is_read_and_a_longer_one_is_refused() {
    assert_eq!(ControlFrame::MAX_BYTES, 65_536);
    let line = |len: usize| {
      let mut bytes = vec![b'a'; len];
      bytes.push(b'\n');
      bytes
    };
    assert_eq!(read_after_sending(vec![line(ControlFrame::MAX_BYTES - 1)]).expect("fits").len(), 65_535);
    // 1 バイトを先に送ると、最後の読み取りの塊が改行を含み、そこで行が 65 536 バイトになる（`<` の境界）。
    let mut rest = line(ControlFrame::MAX_BYTES);
    let first = rest.drain(..1).collect();
    let over = read_after_sending(vec![first, rest]).map_err(|e| e.kind());
    assert_eq!(over.err(), Some(std::io::ErrorKind::InvalidData));
    let flood = read_after_sending(vec![vec![b'a'; ControlFrame::MAX_BYTES + 10]]).map_err(|e| e.kind());
    assert_eq!(flood.err(), Some(std::io::ErrorKind::InvalidData), "no newline within the limit");
  }

  #[test]
  fn a_short_line_is_returned_without_its_newline_and_eof_before_it_is_reported() {
    assert_eq!(read_after_sending(vec![b"{}\nrest".to_vec()]).expect("line"), b"{}");
    let eof = read_after_sending(vec![b"{}".to_vec()]).map_err(|e| e.kind());
    assert_eq!(eof.err(), Some(std::io::ErrorKind::UnexpectedEof));
  }

  /// デーモンが応答を書いて閉じた後にクライアントが読み始める並び（macOS は期限の設定を `EINVAL` で断る）でも、
  /// 応答の行を読む。
  #[test]
  fn a_reply_from_a_peer_that_already_closed_is_still_read() {
    let (mut writer, mut reader) = UnixStream::pair().expect("pair");
    writer.write_all(b"{\"v\":1}\n").expect("reply");
    drop(writer);
    let line = ControlFrame::read_line(&mut reader, Duration::from_secs(5)).expect("the buffered reply");
    assert_eq!(line, b"{\"v\":1}");
    let (writer, mut closed) = UnixStream::pair().expect("pair");
    drop(writer);
    let eof = ControlFrame::read_line(&mut closed, Duration::from_secs(5)).map_err(|e| e.kind());
    assert_eq!(eof.err(), Some(std::io::ErrorKind::UnexpectedEof));
  }

  /// 0 の期限は期限なしにならず、書き込みの前に `InvalidInput` で断る（REV47-010）。
  #[test]
  fn a_zero_deadline_is_refused_instead_of_blocking_forever() {
    let (mut writer, _reader) = UnixStream::pair().expect("pair");
    let zero = ControlFrame::write_line(&mut writer, "{}", Duration::ZERO).map_err(|e| e.kind());
    assert_eq!(zero.err(), Some(std::io::ErrorKind::InvalidInput));
    assert!(ControlFrame::write_line(&mut writer, "{}", Duration::from_secs(1)).is_ok());
  }

  /// 期限の設定の失敗は、相手が閉じた後の `EINVAL` でなければそのまま返す（期限なしで続けない）。
  #[test]
  fn a_timeout_failure_other_than_the_closed_peer_einval_is_returned() {
    let refused = super::set_timeout(Duration::from_secs(1), |_| Err(std::io::Error::other("setsockopt failed")));
    assert_eq!(refused.map_err(|e| e.kind()).err(), Some(std::io::ErrorKind::Other));
  }

  /// 期限切れでも割り込みでもない読み取りの失敗は、期限まで待たずにそのまま返す。接続していないソケット
  /// （待ち受けのソケットを `UnixStream` として読む）で起こす。
  #[test]
  fn a_read_error_other_than_a_timeout_is_returned_as_is() {
    use std::io::Read;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixListener;
    use std::time::Instant;

    let dir = tempfile::Builder::new().prefix("wsf").tempdir_in("/tmp").expect("tempdir");
    let unconnected =
      |name: &str| UnixStream::from(OwnedFd::from(UnixListener::bind(dir.path().join(name)).expect("bind")));
    let expected = unconnected("a").read(&mut [0u8; 1]).expect_err("an unconnected socket cannot be read").kind();
    assert_ne!(expected, std::io::ErrorKind::TimedOut);
    let started = Instant::now();
    let error = ControlFrame::read_line(&mut unconnected("b"), Duration::from_secs(3)).expect_err("read fails");
    assert_eq!(error.kind(), expected);
    assert!(started.elapsed() < Duration::from_secs(2), "returned before the deadline");
  }
}
