//! `ControlClient` の失敗（どれも安全側の拒否で、CLI の終了コードは 3）。

use core::fmt;

/// 接続失敗・期限切れ・版ずれ・応答の破損を区別する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlClientError {
  /// ソケットに接続できない（デーモン不在：`ENOENT`・`ECONNREFUSED` など）。
  Unreachable,
  /// 期限内に応答が来なかった（接続はできたが応答しない）。
  Timeout,
  /// 応答の `v` が 1 でない、または知らない符号（クライアントとデーモンの版ずれ）。
  VersionMismatch,
  /// 応答が JSON 1 行として読めない・相関 ID が違う。
  Malformed,
}

impl ControlClientError {
  /// CLI の終了コード（実行環境の異常）。
  pub const fn exit_code(self) -> u8 {
    3
  }
}

impl fmt::Display for ControlClientError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      | Self::Unreachable => "daemon unreachable",
      | Self::Timeout => "daemon did not answer in time",
      | Self::VersionMismatch => "daemon speaks another protocol version",
      | Self::Malformed => "daemon answered with a malformed response",
    })
  }
}

impl std::error::Error for ControlClientError {}
