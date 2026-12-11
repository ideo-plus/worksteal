//! 実行ファイルの指定の失敗。

use core::fmt;

/// 実行ファイルを絶対パスとして固定できなかった理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramError {
  /// 絶対パスでない、`..` を含む、または NUL を含む。
  NotAbsolute,
  /// 名前に `/` が入っている、または空である（検索には素の名前だけを渡す）。
  NotBareName,
  /// 検索パスのどこにも実行可能なファイルがない。
  NotFound,
}

impl fmt::Display for ProgramError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::NotAbsolute => f.write_str("program path must be absolute without `..` or NUL"),
      | Self::NotBareName => f.write_str("program name to resolve must be a non-empty name without `/`"),
      | Self::NotFound => f.write_str("program was not found as an executable file in the search path"),
    }
  }
}

impl std::error::Error for ProgramError {}
