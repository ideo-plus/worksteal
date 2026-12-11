//! `parse_head` の境界と性質（H1〜H6）。

use proptest::prelude::*;
use worksteal_runtime::{HeadParse, HttpLimits, HttpReject, parse_head};

fn limits() -> HttpLimits {
  HttpLimits::default()
}

fn parse(text: &str) -> HeadParse {
  parse_head(text.as_bytes(), &limits())
}

fn rejected(text: &str) -> Option<HttpReject> {
  match parse(text) {
    | HeadParse::Rejected(reject) => Some(reject),
    | _ => None,
  }
}

/// 正しい要求の部品。
#[derive(Debug, Clone)]
struct Request {
  post: bool,
  target: String,
  headers: Vec<(String, String)>,
  body_len: u64,
}

impl Request {
  fn lines(&self) -> Vec<String> {
    let mut lines: Vec<String> = self.headers.iter().map(|(n, v)| format!("{n}: {v}")).collect();
    if self.post {
      lines.push(format!("Content-Length: {}", self.body_len));
    }
    lines
  }

  fn render(&self, lines: &[String]) -> String {
    let method = if self.post { "POST" } else { "GET" };
    let mut text = format!("{method} {} HTTP/1.1\r\n", self.target);
    for line in lines {
      text.push_str(line);
      text.push_str("\r\n");
    }
    text.push_str("\r\n");
    text
  }
}

fn token() -> impl Strategy<Value = String> {
  "[A-Za-z0-9!#$&'*+.^_`|~-]{1,16}".prop_filter("reserved header", |name| {
    !["content-length", "transfer-encoding", "expect"].iter().any(|r| name.eq_ignore_ascii_case(r))
  })
}

fn request() -> impl Strategy<Value = Request> {
  (
    any::<bool>(),
    "/[A-Za-z0-9/._~!$&'()*+,;=:@-]{0,40}",
    prop::collection::vec((token(), "[ -~]{0,40}".prop_map(|v| v.trim().to_string())), 0..12),
    0u64..=1024,
  )
    .prop_map(|(post, target, headers, body_len)| Request { post, target, headers, body_len })
}

fn random_case(text: &str, mask: u64) -> String {
  text
    .chars()
    .enumerate()
    .map(|(i, c)| if (mask >> (i % 64)) & 1 == 1 { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() })
    .collect()
}

/// 接頭辞を 1 バイトずつ伸ばして呼び直したときの最初の確定結果。
fn first_verdict(bytes: &[u8], limits: &HttpLimits) -> HeadParse {
  (0..=bytes.len())
    .map(|end| parse_head(bytes.get(..end).unwrap_or_default(), limits))
    .find(|verdict| *verdict != HeadParse::Incomplete)
    .unwrap_or(HeadParse::Incomplete)
}

fn small_limits() -> impl Strategy<Value = HttpLimits> {
  (8usize..=64, 16usize..=256, 1usize..=6).prop_map(|(max_request_line, max_header_bytes, max_headers)| HttpLimits {
    max_request_line,
    max_header_bytes,
    max_headers,
    ..HttpLimits::default()
  })
}

proptest! {
  /// H1：64 KiB 以下の任意のバイト列でパニックしない。
  #[test]
  fn h1_never_panics_on_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..=65536)) {
    let _ = parse_head(&bytes, &limits());
  }

  /// H1（行の形をした入力）：CRLF・コロン・空白が多い入力でもパニックしない。
  #[test]
  fn h1_never_panics_on_line_shaped_bytes(
    bytes in prop::collection::vec(prop::sample::select(b"GETPOST /:a\r\n\t%?\x80".to_vec()), 0..4096),
  ) {
    let _ = parse_head(&bytes, &limits());
  }

  /// H1（ヘッダまで届く行の形）：正しい要求行の後に行の形をしたバイトを続けても、パニックしない。
  #[test]
  fn h1_never_panics_on_line_shaped_headers(
    method in prop::sample::select(vec!["GET", "POST"]),
    bytes in prop::collection::vec(prop::sample::select(b"Content-Length:Transfer-Encoding Expect 0129\r\n\t%?\x80".to_vec()), 0..4096),
  ) {
    let mut input = format!("{method} / HTTP/1.1\r\n").into_bytes();
    input.extend_from_slice(&bytes);
    let _ = parse_head(&input, &limits());
  }

  /// H2：1 バイトずつ与えても、最初に確定した結果は全体を与えた結果と同じ（上限の境界と構文違反が交わる小さな上限で試す）。
  #[test]
  fn h2_split_invariance(
    req in request(),
    noise in prop::collection::vec(any::<u8>(), 0..16),
    at in any::<prop::sample::Index>(),
    limits in prop_oneof![Just(HttpLimits::default()), small_limits()],
  ) {
    let mut bytes = req.render(&req.lines()).into_bytes();
    let position = at.index(bytes.len() + 1);
    let tail = bytes.split_off(position);
    bytes.extend_from_slice(&noise);
    bytes.extend_from_slice(&tail);
    prop_assert_eq!(first_verdict(&bytes, &limits), parse_head(&bytes, &limits));
  }

  /// H3：`Transfer-Encoding` は大文字小文字・値の空白・位置によらず必ず 501。
  #[test]
  fn h3_transfer_encoding_is_always_rejected(
    req in request(),
    mask in any::<u64>(),
    value in "[ \t]{0,3}[a-z, ]{0,20}[ \t]{0,3}",
    at in any::<prop::sample::Index>(),
  ) {
    let mut lines = req.lines();
    lines.insert(at.index(lines.len() + 1), format!("{}:{value}", random_case("transfer-encoding", mask)));
    let rendered = req.render(&lines);
    prop_assert_eq!(rejected(&rendered), Some(HttpReject::TransferEncoding));
  }

  /// H4：`Content-Length` が 2 個以上なら、値が同じでも 400。
  #[test]
  fn h4_duplicate_content_length_is_rejected(
    req in request(),
    mask in any::<u64>(),
    same in any::<bool>(),
    other in 0u64..=9_999_999_999,
    at in any::<prop::sample::Index>(),
  ) {
    let mut lines = req.lines();
    if !req.post {
      lines.push("Content-Length: 0".to_string());
    }
    let value = if same { req.body_len } else { other };
    lines.insert(at.index(lines.len() + 1), format!("{}: {value}", random_case("content-length", mask)));
    let rendered = req.render(&lines);
    prop_assert_eq!(rejected(&rendered), Some(HttpReject::BadRequest));
  }

  /// H5：正しい要求は受理され、メソッド・パス・ヘッダ・CL・本文の位置が元と一致する（値の前後の OWS は除かれる）。
  #[test]
  fn h5_valid_requests_round_trip(
    req in request(),
    pads in prop::collection::vec(("[ \t]{0,2}", "[ \t]{0,2}"), 12),
    body in prop::collection::vec(any::<u8>(), 0..32),
  ) {
    let lines = req.lines();
    let mut wire: Vec<String> =
      req.headers.iter().zip(&pads).map(|((n, v), (lead, trail))| format!("{n}:{lead}{v}{trail}")).collect();
    wire.extend(lines.get(req.headers.len()..).unwrap_or_default().iter().cloned());
    let head_text = req.render(&wire);
    let mut bytes = head_text.clone().into_bytes();
    bytes.extend_from_slice(&body);
    let HeadParse::Complete { head, body_offset } = parse_head(&bytes, &limits()) else {
      return Err(TestCaseError::fail(format!("rejected: {head_text:?}")));
    };
    prop_assert_eq!(head.method(), if req.post { "POST" } else { "GET" });
    prop_assert_eq!(head.target(), req.target.as_str());
    prop_assert_eq!(head.content_length(), req.post.then_some(req.body_len));
    prop_assert_eq!(body_offset, head_text.len());
    let names: Vec<String> = head.headers().iter().map(|(n, v)| format!("{n}: {v}")).collect();
    prop_assert_eq!(names, lines);
  }

  /// H6：ヘッダの合計が上限ちょうどなら受理、1 バイトでも超えたら 431。
  #[test]
  fn h6_header_total_boundary(count in 1usize..=64, max in 400usize..=20_000, over in any::<bool>()) {
    let custom = HttpLimits { max_header_bytes: max, ..HttpLimits::default() };
    let total = max + usize::from(over);
    // 各行は "hNN:" + 値 + CRLF で、値を除くと 6 バイト。
    let fill = total - 6 * count;
    let mut text = String::from("GET / HTTP/1.1\r\n");
    for i in 0..count {
      let len = fill / count + usize::from(i < fill % count);
      text.push_str(&format!("h{i:02}:{}\r\n", "a".repeat(len)));
    }
    text.push_str("\r\n");
    let verdict = parse_head(text.as_bytes(), &custom);
    if over {
      prop_assert_eq!(verdict, HeadParse::Rejected(HttpReject::HeaderFieldsTooLarge));
    } else {
      prop_assert!(matches!(verdict, HeadParse::Complete { .. }), "{:?}", verdict);
    }
  }
}

#[test]
fn request_line_rules() {
  assert_eq!(rejected("GET / HTTP/1.0\r\n\r\n"), Some(HttpReject::VersionNotSupported));
  assert_eq!(rejected("GET / HTTP/2.0\r\n\r\n"), Some(HttpReject::VersionNotSupported));
  assert_eq!(rejected("GET / HTTP/1.1x\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET / HTTP/1.1\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET / HTTP/1.1\r\nA: b\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET /a?b=1 HTTP/1.1\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET /a%20 HTTP/1.1\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET  / HTTP/1.1\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET * HTTP/1.1\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("DELETE / HTTP/1.1\r\n\r\n"), Some(HttpReject::MethodNotImplemented));
  assert_eq!(rejected("GET /\r HTTP/1.1\r\n\r\n"), Some(HttpReject::BadRequest));
}

#[test]
fn request_line_length_boundary() {
  let max = limits().max_request_line;
  let fit = format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(max - "GET / HTTP/1.1".len()));
  assert!(matches!(parse(&fit), HeadParse::Complete { .. }));
  let over = format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(max + 1 - "GET / HTTP/1.1".len()));
  assert_eq!(rejected(&over), Some(HttpReject::UriTooLong));
  assert_eq!(parse_head(&vec![b'G'; max], &limits()), HeadParse::Incomplete);
  assert_eq!(parse_head(&vec![b'G'; max + 1], &limits()), HeadParse::Rejected(HttpReject::UriTooLong));
}

#[test]
fn header_rules() {
  assert_eq!(rejected("GET / HTTP/1.1\r\nA: b\r\n c\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET / HTTP/1.1\r\nA : b\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("GET / HTTP/1.1\r\nA\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(
    parse_head(b"GET / HTTP/1.1\r\nA: \xc3\xa9\r\n\r\n", &limits()),
    HeadParse::Rejected(HttpReject::BadRequest)
  );
  assert_eq!(rejected("POST / HTTP/1.1\r\nContent-Length: +5\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("POST / HTTP/1.1\r\nContent-Length: 12345678901\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(rejected("POST / HTTP/1.1\r\nContent-Length: 1, 1\r\n\r\n"), Some(HttpReject::BadRequest));
  assert_eq!(
    rejected("POST / HTTP/1.1\r\nExpect: something\r\nContent-Length: 1\r\n\r\n"),
    Some(HttpReject::ExpectationFailed)
  );
  assert_eq!(rejected("POST / HTTP/1.1\r\n\r\n"), Some(HttpReject::LengthRequired));
  assert_eq!(rejected("POST / HTTP/1.1\r\nContent-Length: 1048577\r\n\r\n"), Some(HttpReject::ContentTooLarge));
  assert_eq!(rejected("GET / HTTP/1.1\r\nContent-Length: 1\r\n\r\n"), Some(HttpReject::BadRequest));
  let text = "POST /webhook HTTP/1.1\r\nexpect:\t100-Continue \r\nContent-Length: 1048576\r\n\r\nbody";
  let HeadParse::Complete { head, body_offset } = parse(text) else {
    panic!("expect 100-continue is accepted");
  };
  assert!(head.expect_continue());
  assert_eq!(
    (head.content_length(), head.header("EXPECT"), body_offset),
    (Some(1_048_576), Some("100-Continue"), text.len() - 4)
  );
  assert!(matches!(parse("GET / HTTP/1.1\r\nContent-Length: 0\r\n\r\n"), HeadParse::Complete { .. }));
}

#[test]
fn header_count_boundary() {
  let with = |count: usize| {
    let mut text = String::from("GET / HTTP/1.1\r\n");
    for i in 0..count {
      text.push_str(&format!("h{i}: v\r\n"));
    }
    text.push_str("\r\n");
    parse(&text)
  };
  assert!(matches!(with(64), HeadParse::Complete { .. }));
  assert_eq!(with(65), HeadParse::Rejected(HttpReject::HeaderFieldsTooLarge));
}

#[test]
fn incomplete_until_the_blank_line() {
  for text in
    ["", "GET", "GET / HTTP/1.1\r", "GET / HTTP/1.1\r\n", "GET / HTTP/1.1\r\nA: b\r\n", "GET / HTTP/1.1\r\n\r"]
  {
    assert_eq!(parse(text), HeadParse::Incomplete, "{text:?}");
  }
}
