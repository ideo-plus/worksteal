//! 制御ソケットのクライアント（CLI・フック・ワーカー用）。デーモン不在・応答なし・版ずれは安全側の拒否。

use std::io;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use super::{ControlClientError, ControlFrame, ControlRequest, ControlResponse, SocketPath};

/// 1 要求を送り、応答を待つ。
#[derive(Debug, Clone)]
pub struct ControlClient {
  socket: SocketPath,
  reply_within: Duration,
}

impl ControlClient {
  /// 既定の応答待ち（サーバ側の読み取りと応答待ちの期限の和）。
  pub const DEFAULT_REPLY_WITHIN: Duration = Duration::from_secs(15);

  /// 要求 1 行（64 KiB 以下）を書き終えるまでの期限。応答待ちとは分ける。
  pub const WRITE_WITHIN: Duration = Duration::from_secs(5);

  /// `socket` へ送るクライアント。
  pub const fn new(socket: SocketPath) -> Self {
    Self { socket, reply_within: Self::DEFAULT_REPLY_WITHIN }
  }

  /// 応答待ちの期限を変える（試験用）。
  #[must_use]
  pub const fn with_reply_within(mut self, within: Duration) -> Self {
    self.reply_within = within;
    self
  }

  /// 送って応答を返す。応答の相関 ID が要求と違えば破損として扱う。
  pub fn send(&self, request: &ControlRequest) -> Result<ControlResponse, ControlClientError> {
    let mut stream = UnixStream::connect(self.socket.as_path()).map_err(|_| ControlClientError::Unreachable)?;
    ControlFrame::write_line(&mut stream, &request.encode(), Self::WRITE_WITHIN)
      .map_err(|_| ControlClientError::Unreachable)?;
    let line = ControlFrame::read_line(&mut stream, self.reply_within).map_err(|error| match error.kind() {
      | io::ErrorKind::TimedOut => ControlClientError::Timeout,
      | io::ErrorKind::UnexpectedEof => ControlClientError::Malformed,
      | _ => ControlClientError::Malformed,
    })?;
    let response = ControlResponse::decode(&line)?;
    if response.id.as_deref() != Some(request.id.as_str()) {
      return Err(ControlClientError::Malformed);
    }
    Ok(response)
  }
}
