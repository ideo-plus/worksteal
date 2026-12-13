//! 6 ポートが共通で返す失敗。

use core::fmt;

use super::PortErrorKind;

/// ポートの失敗。`detail` は 1 KiB までに切り詰める。秘密値を含めないのは呼び出し側（アダプタ）の責務である。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortError {
  kind: PortErrorKind,
  detail: String,
}

impl PortError {
  /// `detail` の最大バイト数。
  pub const MAX_DETAIL_BYTES: usize = 1024;

  /// 失敗を作る。`detail` は UTF-8 の文字境界で 1 KiB 以内に切り詰める。
  pub fn new(kind: PortErrorKind, detail: &str) -> Self {
    let mut end = detail.len().min(Self::MAX_DETAIL_BYTES);
    while !detail.is_char_boundary(end) {
      end -= 1;
    }
    Self { kind, detail: detail.get(..end).unwrap_or_default().to_string() }
  }

  /// 種類を返す。
  pub const fn kind(&self) -> PortErrorKind {
    self.kind
  }

  /// 詳細を返す。
  pub fn detail(&self) -> &str {
    &self.detail
  }

  /// 再試行してよい失敗か（`Unavailable`・`RateLimited`・`StartUnconfirmed`・`LookupHeld`・`StopUnknown`）。
  pub const fn is_retryable(&self) -> bool {
    matches!(
      self.kind,
      PortErrorKind::Unavailable
        | PortErrorKind::RateLimited
        | PortErrorKind::StartUnconfirmed
        | PortErrorKind::LookupHeld(_)
        | PortErrorKind::StopUnknown
    )
  }
}

impl fmt::Display for PortError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{:?}: {}", self.kind, self.detail)
  }
}

impl std::error::Error for PortError {}

#[cfg(test)]
mod tests {
  use super::{PortError, PortErrorKind};

  #[test]
  fn truncates_detail_on_char_boundary() {
    let long = "あ".repeat(1000);
    let error = PortError::new(PortErrorKind::Malformed, &long);
    assert!(error.detail().len() <= PortError::MAX_DETAIL_BYTES);
    assert_eq!(error.detail().len(), 1023);
    assert!(long.starts_with(error.detail()));
  }

  #[test]
  fn only_unavailable_and_rate_limited_are_retryable() {
    let retryable = |kind| PortError::new(kind, "x").is_retryable();
    assert!(retryable(PortErrorKind::Unavailable));
    assert!(retryable(PortErrorKind::RateLimited));
    assert!(!retryable(PortErrorKind::Malformed));
    assert!(!retryable(PortErrorKind::Rejected));
  }
}
