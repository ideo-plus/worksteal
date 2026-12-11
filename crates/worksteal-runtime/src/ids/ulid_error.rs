//! ULID の解析・生成の失敗理由。

use core::fmt;

/// `TaskUlid::parse` と `MonotonicUlidGenerator::next` の失敗理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UlidError {
  /// バイト長が 26 ではない。
  Length {
    /// 入力のバイト長。
    len: usize,
  },
  /// Crockford Base32 の字母（`0-9A-HJKMNP-TV-Z`、大文字のみ）にないバイトがある。
  InvalidChar {
    /// 最初に見つかった不正バイトの位置。
    index: usize,
  },
  /// 先頭文字が `'7'` より大きく、128 bit に収まらない。
  Overflow,
  /// 時刻が 48 bit（ミリ秒）に収まらない。
  TimestampOutOfRange,
  /// 同じミリ秒の中で乱数部 80 bit を使い切った。
  MonotonicOverflow,
  /// OS の乱数源から読めなかった。
  EntropyUnavailable,
}

impl fmt::Display for UlidError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::Length { len } => write!(f, "ULID must be 26 bytes, got {len}"),
      | Self::InvalidChar { index } => write!(f, "ULID has a non-Crockford-Base32 byte at index {index}"),
      | Self::Overflow => f.write_str("ULID exceeds 128 bits (first character must be 0-7)"),
      | Self::TimestampOutOfRange => f.write_str("ULID timestamp exceeds 48 bits"),
      | Self::MonotonicOverflow => f.write_str("ULID random part overflowed within one millisecond"),
      | Self::EntropyUnavailable => f.write_str("OS entropy source is unavailable"),
    }
  }
}

impl std::error::Error for UlidError {}
