//! 再読込失敗の通知に載せる設定違反の写し。

use crate::{ConfigErrorCode, ConfigViolation, FieldPath};

/// 設定違反 1 件の写し（コード・パス・理由）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedViolation {
  /// エラーコード。
  pub code: ConfigErrorCode,
  /// 違反したフィールド。
  pub path: FieldPath,
  /// 理由。
  pub message: String,
}

impl ReportedViolation {
  /// 設定違反を写す。
  pub fn from_violation(violation: &ConfigViolation) -> Self {
    Self { code: violation.code(), path: violation.path().clone(), message: violation.message().to_string() }
  }
}
