//! 検査を通った要求の先頭（要求行とヘッダ）。

/// 検査を通った要求の先頭。`parse_head` だけが作る。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestHead {
  pub(super) method: String,
  pub(super) target: String,
  pub(super) headers: Vec<(String, String)>,
  pub(super) content_length: Option<u64>,
  pub(super) expect_continue: bool,
}

impl RequestHead {
  /// メソッド（`GET` か `POST`）。
  pub fn method(&self) -> &str {
    &self.method
  }

  /// request-target（`/` で始まり、クエリと `%` を含まない）。
  pub fn target(&self) -> &str {
    &self.target
  }

  /// ヘッダ（受信順。名前は受信したままの大文字小文字、値は前後の空白を除いたもの）。
  pub fn headers(&self) -> &[(String, String)] {
    &self.headers
  }

  /// 名前が一致する（大文字小文字を区別しない）最初のヘッダの値。
  pub fn header(&self, name: &str) -> Option<&str> {
    self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
  }

  /// 名前が一致するヘッダの数。
  pub fn header_count(&self, name: &str) -> usize {
    self.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).count()
  }

  /// `Content-Length`。
  pub const fn content_length(&self) -> Option<u64> {
    self.content_length
  }

  /// `Expect: 100-continue` があるか。
  pub const fn expect_continue(&self) -> bool {
    self.expect_continue
  }
}
