//! ループバック HTTP/1.1 の応答。

use super::HttpReject;
use super::head_parse::is_token;

/// 応答。常に `Content-Length`・`Content-Type`・`Connection: close` を付け、keep-alive は扱わない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
  status: u16,
  reason: &'static str,
  content_type: &'static str,
  extra_headers: Vec<(&'static str, String)>,
  body: Vec<u8>,
}

impl HttpResponse {
  const RESERVED: [&'static str; 4] = ["content-length", "content-type", "connection", "transfer-encoding"];

  /// 本文が空の応答を作る。
  pub const fn new(status: u16, reason: &'static str) -> Self {
    Self { status, reason, content_type: "text/plain; charset=utf-8", extra_headers: Vec::new(), body: Vec::new() }
  }

  /// 拒否の応答（ステータスと理由句だけで、本文に詳細を入れない）。
  pub const fn from_reject(reject: HttpReject) -> Self {
    Self::new(reject.status(), reject.reason())
  }

  /// 本文を設定する。
  pub fn with_body(mut self, content_type: &'static str, body: Vec<u8>) -> Self {
    self.content_type = content_type;
    self.body = body;
    self
  }

  /// ヘッダを足す（`Allow` など）。名前が token でないもの・固定ヘッダと重なるものは無視し、
  /// 値からは表示可能 ASCII・空白・タブ以外のバイト（CR・LF を含む）を取り除く。
  pub fn with_header(mut self, name: &'static str, value: &str) -> Self {
    if is_token(name) && !Self::RESERVED.iter().any(|reserved| name.eq_ignore_ascii_case(reserved)) {
      let clean = value.chars().filter(|c| *c == ' ' || *c == '\t' || c.is_ascii_graphic()).collect();
      self.extra_headers.push((name, clean));
    }
    self
  }

  /// ステータスコード。
  pub const fn status(&self) -> u16 {
    self.status
  }

  /// 送信するバイト列。
  pub fn to_bytes(&self) -> Vec<u8> {
    let mut head = format!(
      "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nContent-Type: {}\r\nConnection: close\r\n",
      self.status,
      self.reason,
      self.body.len(),
      self.content_type
    );
    for (name, value) in &self.extra_headers {
      head.push_str(name);
      head.push_str(": ");
      head.push_str(value);
      head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(&self.body);
    bytes
  }
}

#[cfg(test)]
mod tests {
  use super::HttpResponse;
  use crate::HttpReject;

  #[test]
  fn reject_response_has_no_detail_and_closes() {
    let bytes = HttpResponse::from_reject(HttpReject::HeaderFieldsTooLarge).to_bytes();
    assert_eq!(
      String::from_utf8(bytes).expect("ascii"),
      "HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nContent-Type: text/plain; \
       charset=utf-8\r\nConnection: close\r\n\r\n"
    );
  }

  #[test]
  fn extra_header_cannot_inject_lines_or_override_framing() {
    let response = HttpResponse::new(405, "Method Not Allowed")
      .with_header("Allow", "POST\r\nX-Evil: 1")
      .with_header("Content-Length", "99")
      .with_header("Bad Name", "x");
    let text = String::from_utf8(response.to_bytes()).expect("ascii");
    assert!(text.contains("Allow: POSTX-Evil: 1\r\n"));
    assert_eq!(text.matches("Content-Length").count(), 1);
    assert!(!text.contains("Bad Name"));
  }
}
