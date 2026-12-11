//! ポート境界の値（dispatch ID・作業ツリーのパス・冪等キー）の検証失敗。

use core::fmt;

/// ポート境界の値の検証失敗。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryValueError {
  /// 1〜64 文字の ASCII 英数・`_`・`-` ではない。
  InvalidDispatchId,
  /// 絶対パスでない、`..` を含む、または NUL を含む。
  InvalidWorktreePath,
  /// 1〜256 バイトの表示可能 ASCII（空白なし）ではない。
  InvalidIdempotencyKey,
}

impl fmt::Display for BoundaryValueError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::InvalidDispatchId => f.write_str("dispatch id must be 1..=64 ASCII alphanumerics, `_` or `-`"),
      | Self::InvalidWorktreePath => f.write_str("worktree path must be absolute without `..` or NUL"),
      | Self::InvalidIdempotencyKey => f.write_str("idempotency key must be 1..=256 printable ASCII bytes"),
    }
  }
}

impl std::error::Error for BoundaryValueError {}
