//! 呼び出し元から注入される UNIX エポック秒の純粋時刻値。

use crate::{DomainError, DurationSecs};

/// UNIX エポック秒を表す純粋時刻型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TimestampSecs(u64);

impl TimestampSecs {
  /// UNIX エポック秒から `TimestampSecs` を生成する。
  pub const fn new(raw: u64) -> Self {
    Self(raw)
  }

  /// 内部の UNIX エポック秒を返す。
  pub const fn get(self) -> u64 {
    self.0
  }

  /// 指定秒数を飽和加算した時刻を返す。
  pub const fn saturating_add(self, duration: DurationSecs) -> Self {
    Self(self.0.saturating_add(duration.get()))
  }

  /// 指定秒数をチェック付きで加算した時刻を返す。
  pub const fn checked_add(self, duration: DurationSecs) -> Result<Self, DomainError> {
    match self.0.checked_add(duration.get()) {
      | Some(v) => Ok(Self(v)),
      | None => Err(DomainError::OutOfRange),
    }
  }

  /// 基準時刻 `earlier` からの経過秒数を飽和減算で返す。
  pub const fn saturating_elapsed_since(self, earlier: Self) -> DurationSecs {
    DurationSecs::new(self.0.saturating_sub(earlier.0))
  }
}
