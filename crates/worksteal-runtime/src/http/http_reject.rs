//! 要求を拒否する理由と応答のステータス。

/// 要求を拒否する理由。応答にはステータスと理由句だけを出し、詳細は本文に入れない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpReject {
  /// 400：構文の誤り（裸の LF・obs-fold・`:` 前の空白・非 ASCII・不正な `Content-Length` とその重複・GET の本文など）。
  BadRequest,
  /// 411：POST に `Content-Length` がない。
  LengthRequired,
  /// 413：`Content-Length` が本文の上限を超える。
  ContentTooLarge,
  /// 414：要求行が上限を超える。
  UriTooLong,
  /// 417：`100-continue` 以外の `Expect`。
  ExpectationFailed,
  /// 431：ヘッダの合計または数が上限を超える。
  HeaderFieldsTooLarge,
  /// 501：`Transfer-Encoding` がある（値によらない）。
  TransferEncoding,
  /// 501：GET・POST 以外のメソッド。
  MethodNotImplemented,
  /// 505：HTTP/1.1 以外のバージョン。
  VersionNotSupported,
}

impl HttpReject {
  /// ステータスコード。
  pub const fn status(self) -> u16 {
    match self {
      | Self::BadRequest => 400,
      | Self::LengthRequired => 411,
      | Self::ContentTooLarge => 413,
      | Self::UriTooLong => 414,
      | Self::ExpectationFailed => 417,
      | Self::HeaderFieldsTooLarge => 431,
      | Self::TransferEncoding | Self::MethodNotImplemented => 501,
      | Self::VersionNotSupported => 505,
    }
  }

  /// 理由句（RFC 9110 の名前）。
  pub const fn reason(self) -> &'static str {
    match self {
      | Self::BadRequest => "Bad Request",
      | Self::LengthRequired => "Length Required",
      | Self::ContentTooLarge => "Content Too Large",
      | Self::UriTooLong => "URI Too Long",
      | Self::ExpectationFailed => "Expectation Failed",
      | Self::HeaderFieldsTooLarge => "Request Header Fields Too Large",
      | Self::TransferEncoding | Self::MethodNotImplemented => "Not Implemented",
      | Self::VersionNotSupported => "HTTP Version Not Supported",
    }
  }
}
