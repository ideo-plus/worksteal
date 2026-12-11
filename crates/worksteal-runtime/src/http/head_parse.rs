//! 要求の先頭の解析（バイト列の純関数）。

use super::{HttpLimits, HttpReject, RequestHead};

/// `parse_head` の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadParse {
  /// まだ判定できない（続きのバイトが要る）。
  Incomplete,
  /// 先頭がそろい、検査を通った。本文は `body_offset` から始まる。
  Complete {
    /// 要求の先頭。
    head: RequestHead,
    /// 本文の開始位置。
    body_offset: usize,
  },
  /// 拒否する。
  Rejected(HttpReject),
}

/// 要求の先頭を解析する。
///
/// 先頭から 1 回だけ走査し、違反を判定できる最初のバイトで結果を決める。そのため、ある接頭辞で
/// `Incomplete` 以外になったら、それより長い入力でも同じ結果になる（受信ループは読むたびに先頭から呼び直してよい）。
/// 許すのは `METHOD SP request-target SP HTTP/1.1 CRLF` とヘッダ行と空行だけで、行末は CRLF 必須である。
pub fn parse_head(buf: &[u8], limits: &HttpLimits) -> HeadParse {
  match parse(buf, limits) {
    | Ok(Some((head, body_offset))) => HeadParse::Complete { head, body_offset },
    | Ok(None) => HeadParse::Incomplete,
    | Err(reject) => HeadParse::Rejected(reject),
  }
}

/// 1 行の切り出し結果。
enum Line<'a> {
  Complete { content: &'a [u8], next: usize },
  Incomplete,
}

fn parse(buf: &[u8], limits: &HttpLimits) -> Result<Option<(RequestHead, usize)>, HttpReject> {
  let Line::Complete { content, next } = take_line(buf, 0, limits.max_request_line, HttpReject::UriTooLong)? else {
    return Ok(None);
  };
  let mut head = parse_request_line(content)?;
  let mut pos = next;
  let mut used = 0usize;
  loop {
    let budget = limits.max_header_bytes.saturating_sub(used).saturating_sub(2);
    let Line::Complete { content, next } = take_line(buf, pos, budget, HttpReject::HeaderFieldsTooLarge)? else {
      return Ok(None);
    };
    if content.is_empty() {
      check_complete(&head, limits)?;
      return Ok(Some((head, next)));
    }
    if head.headers.len() >= limits.max_headers {
      return Err(HttpReject::HeaderFieldsTooLarge);
    }
    add_header(&mut head, content)?;
    used = used.saturating_add(content.len()).saturating_add(2);
    pos = next;
  }
}

/// `start` から CRLF までを切り出す。中身が `limit` バイトを超えた時点で `too_long`、
/// 裸の LF・CR・表示できないバイトでその時点で 400 にする。
fn take_line(buf: &[u8], start: usize, limit: usize, too_long: HttpReject) -> Result<Line<'_>, HttpReject> {
  let mut index = start;
  loop {
    let Some(&byte) = buf.get(index) else { return Ok(Line::Incomplete) };
    match byte {
      | b'\r' => {
        return match buf.get(index.saturating_add(1)) {
          | None => Ok(Line::Incomplete),
          | Some(b'\n') => {
            let content = buf.get(start..index).unwrap_or_default();
            Ok(Line::Complete { content, next: index.saturating_add(2) })
          },
          | Some(_) => Err(HttpReject::BadRequest),
        };
      },
      | b'\n' => return Err(HttpReject::BadRequest),
      | _ if index.saturating_sub(start) >= limit => return Err(too_long),
      | _ if !is_field_byte(byte) => return Err(HttpReject::BadRequest),
      | _ => index = index.saturating_add(1),
    }
  }
}

const fn is_field_byte(byte: u8) -> bool {
  matches!(byte, b'\t' | 0x20..=0x7E)
}

fn parse_request_line(line: &[u8]) -> Result<RequestHead, HttpReject> {
  let text = core::str::from_utf8(line).map_err(|_| HttpReject::BadRequest)?;
  let mut parts = text.split(' ');
  let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next())
  else {
    return Err(HttpReject::BadRequest);
  };
  check_version(version)?;
  if !is_token(method) || !is_origin_target(target) {
    return Err(HttpReject::BadRequest);
  }
  Ok(RequestHead {
    method: method.to_string(),
    target: target.to_string(),
    headers: Vec::new(),
    content_length: None,
    expect_continue: false,
  })
}

fn check_version(version: &str) -> Result<(), HttpReject> {
  if version == "HTTP/1.1" {
    return Ok(());
  }
  match version.strip_prefix("HTTP/").map(str::as_bytes) {
    | Some([major, b'.', minor]) if major.is_ascii_digit() && minor.is_ascii_digit() => {
      Err(HttpReject::VersionNotSupported)
    },
    | _ => Err(HttpReject::BadRequest),
  }
}

fn is_origin_target(target: &str) -> bool {
  target.starts_with('/') && target.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'?' | b'%' | b'#'))
}

/// RFC 9110 の token（1 文字以上の tchar）。
pub(super) fn is_token(text: &str) -> bool {
  !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn add_header(head: &mut RequestHead, line: &[u8]) -> Result<(), HttpReject> {
  if matches!(line.first(), Some(b' ' | b'\t')) {
    return Err(HttpReject::BadRequest);
  }
  let text = core::str::from_utf8(line).map_err(|_| HttpReject::BadRequest)?;
  let Some((name, value)) = text.split_once(':') else { return Err(HttpReject::BadRequest) };
  if !is_token(name) {
    return Err(HttpReject::BadRequest);
  }
  let value = value.trim_matches([' ', '\t']);
  if name.eq_ignore_ascii_case("transfer-encoding") {
    return Err(HttpReject::TransferEncoding);
  }
  if name.eq_ignore_ascii_case("content-length") {
    head.content_length = Some(parse_content_length(head.content_length, value)?);
  } else if name.eq_ignore_ascii_case("expect") {
    if !value.eq_ignore_ascii_case("100-continue") {
      return Err(HttpReject::ExpectationFailed);
    }
    head.expect_continue = true;
  }
  head.headers.push((name.to_string(), value.to_string()));
  Ok(())
}

fn parse_content_length(previous: Option<u64>, value: &str) -> Result<u64, HttpReject> {
  let well_formed = (1..=10).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit());
  if previous.is_some() || !well_formed {
    return Err(HttpReject::BadRequest);
  }
  value.parse().map_err(|_| HttpReject::BadRequest)
}

fn check_complete(head: &RequestHead, limits: &HttpLimits) -> Result<(), HttpReject> {
  match (head.method.as_str(), head.content_length) {
    | ("GET", Some(length)) if length > 0 => Err(HttpReject::BadRequest),
    | ("GET", _) => Ok(()),
    | ("POST", None) => Err(HttpReject::LengthRequired),
    | ("POST", Some(length)) if length > limits.max_body_bytes => Err(HttpReject::ContentTooLarge),
    | ("POST", Some(_)) => Ok(()),
    | _ => Err(HttpReject::MethodNotImplemented),
  }
}
