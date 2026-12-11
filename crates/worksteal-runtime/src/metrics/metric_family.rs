//! Prometheus の 1 系列（`# HELP`・`# TYPE` と標本の並び）。

use core::fmt::Write as _;

/// 1 系列。ラベルの名前は固定、値は描画時にエスケープする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricFamily {
  /// 系列名（`worksteal_` 接頭辞）。
  pub name: &'static str,
  /// 説明（固定の文面）。
  pub help: &'static str,
  /// `gauge` か `counter`。
  pub kind: &'static str,
  /// 標本：ラベルの `(名前, 値)` の並びと値。
  pub samples: Vec<(Vec<(&'static str, String)>, u64)>,
}

impl MetricFamily {
  /// テキスト形式（0.0.4）で書く。
  pub fn render_into(&self, out: &mut String) {
    let _ = writeln!(out, "# HELP {} {}", self.name, self.help);
    let _ = writeln!(out, "# TYPE {} {}", self.name, self.kind);
    for (labels, value) in &self.samples {
      out.push_str(self.name);
      if !labels.is_empty() {
        out.push('{');
        for (index, (name, value)) in labels.iter().enumerate() {
          if index > 0 {
            out.push(',');
          }
          let _ = write!(out, "{name}=\"{}\"", escape_label(value));
        }
        out.push('}');
      }
      let _ = writeln!(out, " {value}");
    }
  }
}

/// ラベル値の `\`・`"`・改行をエスケープする。
pub(crate) fn escape_label(value: &str) -> String {
  let mut escaped = String::with_capacity(value.len());
  for c in value.chars() {
    match c {
      | '\\' => escaped.push_str("\\\\"),
      | '"' => escaped.push_str("\\\""),
      | '\n' => escaped.push_str("\\n"),
      | other => escaped.push(other),
    }
  }
  escaped
}

#[cfg(test)]
mod tests {
  use super::escape_label;

  #[test]
  fn label_values_escape_backslash_quote_and_newline() {
    assert_eq!(escape_label("a\\b\"c\nd"), "a\\\\b\\\"c\\nd");
  }
}
