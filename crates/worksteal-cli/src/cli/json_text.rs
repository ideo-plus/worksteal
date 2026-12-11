//! 出力用の JSON 文字列の引用（`serde_json` に依存せず、制御文字・`"`・`\` を逃がす）。

use std::fmt::Write as _;

/// `text` を JSON の文字列リテラルにする。
pub(crate) fn quote(text: &str) -> String {
  let mut out = String::with_capacity(text.len().saturating_add(2));
  out.push('"');
  for ch in text.chars() {
    match ch {
      | '"' => out.push_str("\\\""),
      | '\\' => out.push_str("\\\\"),
      | '\n' => out.push_str("\\n"),
      | '\r' => out.push_str("\\r"),
      | '\t' => out.push_str("\\t"),
      | c if u32::from(c) < 0x20 => {
        let _ = write!(out, "\\u{:04x}", u32::from(c));
      },
      | c => out.push(c),
    }
  }
  out.push('"');
  out
}

#[cfg(test)]
mod tests {
  use super::quote;

  #[test]
  fn quotes_escape_specials_and_control_characters() {
    assert_eq!(quote("a\"b\\c\nd\u{1}é"), "\"a\\\"b\\\\c\\nd\\u0001é\"");
    assert_eq!(quote(""), "\"\"");
    assert_eq!(quote(" \u{1f}"), "\" \\u001f\"");
  }
}
