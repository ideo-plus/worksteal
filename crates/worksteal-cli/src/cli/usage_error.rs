//! 使い方の誤り（終了コード 64）。利用者が渡した値は文面に写さない（秘密を貼り付けた誤入力を出力へ漏らさない）。

use core::fmt;

/// 固定の理由だけを持つ使い方の誤り。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageError {
  reason: &'static str,
}

impl UsageError {
  /// 理由から作る。
  pub const fn new(reason: &'static str) -> Self {
    Self { reason }
  }

  /// 理由。
  pub const fn reason(self) -> &'static str {
    self.reason
  }
}

impl fmt::Display for UsageError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.reason)
  }
}

impl From<lexopt::Error> for UsageError {
  fn from(error: lexopt::Error) -> Self {
    Self::new(match error {
      | lexopt::Error::MissingValue { .. } => "an option is missing its value",
      | lexopt::Error::UnexpectedOption(_) => "unknown option",
      | lexopt::Error::UnexpectedArgument(_) => "unexpected positional argument",
      | lexopt::Error::UnexpectedValue { .. } => "a flag does not take a value",
      | lexopt::Error::NonUnicodeValue(_) => "a value is not valid UTF-8",
      | lexopt::Error::ParsingFailed { .. } | lexopt::Error::Custom(_) => "invalid value",
    })
  }
}
