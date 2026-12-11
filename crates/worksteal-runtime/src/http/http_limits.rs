//! ループバック HTTP/1.1 の受信上限。

use std::time::Duration;

/// ループバック HTTP/1.1 の受信上限。
///
/// - 要求行：CRLF を除いたバイト数が `max_request_line` を超えたら 414。
/// - ヘッダの合計：各ヘッダ行の「CRLF を除いたバイト数 + 2（CRLF）」の総和。終端の空行は数えない。
///   `max_header_bytes` を超えたら 431、ちょうどなら受理する。
/// - ヘッダの数：`max_headers` を超えたら 431。
/// - 接続の総期限：受け付けてから `connection_deadline` を過ぎたら、応答せずに閉じる。
/// - 本文：`Content-Length` が `max_body_bytes` を超えたら、本文を読まずに 413。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpLimits {
  /// 要求行の上限バイト数（CRLF を除く）。
  pub max_request_line: usize,
  /// ヘッダの合計の上限バイト数。
  pub max_header_bytes: usize,
  /// ヘッダの最大数。
  pub max_headers: usize,
  /// 1 接続の総期限。
  pub connection_deadline: Duration,
  /// 本文の上限バイト数。
  pub max_body_bytes: u64,
}

impl Default for HttpLimits {
  fn default() -> Self {
    Self {
      max_request_line: 8 * 1024,
      max_header_bytes: 16 * 1024,
      max_headers: 64,
      connection_deadline: Duration::from_secs(5),
      max_body_bytes: 1024 * 1024,
    }
  }
}
