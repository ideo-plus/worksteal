//! GitHub Webhook の `X-Hub-Signature-256` の検証。

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::{RequestHead, SecretValue};

const SIGNATURE_HEADER: &str = "X-Hub-Signature-256";
const PREFIX: &str = "sha256=";
const DIGEST_BYTES: usize = 32;

/// 本文の HMAC-SHA256 署名を定数時間で検証する。
///
/// `X-Hub-Signature-256` がちょうど 1 個あり、値が `sha256=` と 16 進 64 文字（大文字・小文字どちらも可）で、
/// 秘密で計算した本文の MAC と一致するときだけ `true` を返す。欠落・重複・形式違反・不一致はすべて `false`
/// （呼び出し側は 401 にする）。
pub fn verify_github_signature(head: &RequestHead, body: &[u8], secret: &SecretValue) -> bool {
  if head.header_count(SIGNATURE_HEADER) != 1 {
    return false;
  }
  let Some(expected) = head.header(SIGNATURE_HEADER).and_then(decode_signature) else { return false };
  let Ok(mut mac) = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes()) else { return false };
  mac.update(body);
  mac.verify_slice(&expected).is_ok()
}

fn decode_signature(value: &str) -> Option<[u8; DIGEST_BYTES]> {
  let hex = value.strip_prefix(PREFIX)?.as_bytes();
  if hex.len() != DIGEST_BYTES * 2 {
    return None;
  }
  let mut out = [0u8; DIGEST_BYTES];
  let (pairs, _) = hex.as_chunks::<2>();
  for (slot, [high, low]) in out.iter_mut().zip(pairs) {
    *slot = (nibble(*high)? << 4) | nibble(*low)?;
  }
  Some(out)
}

const fn nibble(byte: u8) -> Option<u8> {
  match byte {
    | b'0'..=b'9' => Some(byte - b'0'),
    | b'a'..=b'f' => Some(byte - b'a' + 10),
    | b'A'..=b'F' => Some(byte - b'A' + 10),
    | _ => None,
  }
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::verify_github_signature;
  use crate::{HeadParse, HttpLimits, RequestHead, SecretValue, parse_head};

  /// GitHub 文書の検証ベクタ。
  const DOC_SECRET: &str = "It's a Secret to Everybody";
  const DOC_BODY: &[u8] = b"Hello, World!";
  const DOC_SIGNATURE: &str = "757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";

  fn head_with(signatures: &[&str]) -> RequestHead {
    let mut raw = String::from("POST /webhook HTTP/1.1\r\nContent-Length: 13\r\n");
    for value in signatures {
      raw.push_str("X-Hub-Signature-256: ");
      raw.push_str(value);
      raw.push_str("\r\n");
    }
    raw.push_str("\r\n");
    match parse_head(raw.as_bytes(), &HttpLimits::default()) {
      | HeadParse::Complete { head, .. } => head,
      | other => panic!("test head must parse: {other:?}"),
    }
  }

  fn secret(text: &str) -> SecretValue {
    SecretValue::from_string(text.to_string()).expect("non-empty secret")
  }

  fn doc_value() -> String {
    format!("sha256={DOC_SIGNATURE}")
  }

  #[test]
  fn github_documentation_vector_is_accepted() {
    assert!(verify_github_signature(&head_with(&[&doc_value()]), DOC_BODY, &secret(DOC_SECRET)));
    let upper = format!("sha256={}", DOC_SIGNATURE.to_ascii_uppercase());
    assert!(verify_github_signature(&head_with(&[&upper]), DOC_BODY, &secret(DOC_SECRET)));
  }

  #[test]
  fn tampered_truncated_or_malformed_signatures_are_rejected() {
    let key = secret(DOC_SECRET);
    let mut flipped = DOC_BODY.to_vec();
    flipped[0] ^= 0x01;
    assert!(!verify_github_signature(&head_with(&[&doc_value()]), &flipped, &key));
    let truncated = format!("sha256={}", &DOC_SIGNATURE[..62]);
    assert!(!verify_github_signature(&head_with(&[&truncated]), DOC_BODY, &key));
    let bad_prefix = format!("SHA256={DOC_SIGNATURE}");
    assert!(!verify_github_signature(&head_with(&[&bad_prefix]), DOC_BODY, &key));
    let sha1 = format!("sha1={DOC_SIGNATURE}");
    assert!(!verify_github_signature(&head_with(&[&sha1]), DOC_BODY, &key));
    let non_hex = format!("sha256={}zz", &DOC_SIGNATURE[..62]);
    assert!(!verify_github_signature(&head_with(&[&non_hex]), DOC_BODY, &key));
    assert!(!verify_github_signature(&head_with(&[&doc_value()]), DOC_BODY, &secret("another secret")));
  }

  #[test]
  fn missing_or_duplicated_header_is_rejected() {
    let key = secret(DOC_SECRET);
    assert!(!verify_github_signature(&head_with(&[]), DOC_BODY, &key));
    assert!(!verify_github_signature(&head_with(&[&doc_value(), &doc_value()]), DOC_BODY, &key));
  }

  #[test]
  fn every_single_bit_flip_of_the_signature_is_rejected() {
    let key = secret(DOC_SECRET);
    let bytes: Vec<u8> =
      (0..32).map(|i| u8::from_str_radix(&DOC_SIGNATURE[i * 2..i * 2 + 2], 16).expect("hex")).collect();
    for bit in 0..256 {
      let mut flipped = bytes.clone();
      flipped[bit / 8] ^= 1 << (bit % 8);
      let hex: String = flipped.iter().map(|b| format!("{b:02x}")).collect();
      assert!(!verify_github_signature(&head_with(&[&format!("sha256={hex}")]), DOC_BODY, &key), "bit {bit}");
    }
  }

  proptest! {
    #[test]
    fn arbitrary_header_values_never_panic(value in "[ -~]{0,100}", body in proptest::collection::vec(any::<u8>(), 0..64)) {
      let key = secret(DOC_SECRET);
      let _ = verify_github_signature(&head_with(&[value.trim()]), &body, &key);
    }

    #[test]
    fn any_body_change_is_rejected(body in proptest::collection::vec(any::<u8>(), 1..256), index in any::<usize>(), mask in 1u8..) {
      use hmac::{Hmac, KeyInit, Mac};
      let key = secret(DOC_SECRET);
      let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(key.as_bytes()).expect("key");
      mac.update(&body);
      let hex: String = mac.finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
      let head = head_with(&[&format!("sha256={hex}")]);
      prop_assert!(verify_github_signature(&head, &body, &key));
      let mut tampered = body.clone();
      let at = index % tampered.len();
      tampered[at] ^= mask;
      prop_assert!(!verify_github_signature(&head, &tampered, &key));
    }
  }
}
