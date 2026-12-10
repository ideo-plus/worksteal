//! 1 件の設定違反（エラーコード・フィールドパス・理由）。

use core::fmt;

use super::{ConfigErrorCode, FieldPath};

/// 検証で見つかった 1 件の違反。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigViolation {
  code: ConfigErrorCode,
  path: FieldPath,
  message: String,
}

impl ConfigViolation {
  /// 違反を生成する。
  pub fn new(code: ConfigErrorCode, path: FieldPath, message: impl Into<String>) -> Self {
    Self { code, path, message: message.into() }
  }

  /// エラーコードを返す。
  pub const fn code(&self) -> ConfigErrorCode {
    self.code
  }

  /// 違反フィールドのパスを返す。
  pub const fn path(&self) -> &FieldPath {
    &self.path
  }

  /// 違反理由と期待される制約を返す。
  pub fn message(&self) -> &str {
    &self.message
  }
}

impl fmt::Display for ConfigViolation {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{} {}: {}", self.code, self.path, self.message)
  }
}
