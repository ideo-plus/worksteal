//! 起動時（終了コード 2）と再読込時に返す全違反の一覧。

use core::fmt;

use super::{ConfigErrorCode, ConfigViolation};

/// 1 件以上の設定違反の一覧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigReport {
  violations: Vec<ConfigViolation>,
}

impl ConfigReport {
  /// 設定エラーで起動を中止するときのプロセス終了コード。
  pub const EXIT_CODE: i32 = 2;

  /// 違反一覧から報告を生成する。
  pub const fn new(violations: Vec<ConfigViolation>) -> Self {
    Self { violations }
  }

  /// 検出順の違反一覧を返す。
  pub fn violations(&self) -> &[ConfigViolation] {
    &self.violations
  }

  /// 指定コードとパスの違反を含むかを返す。
  pub fn contains(&self, code: ConfigErrorCode, path: &str) -> bool {
    self.violations.iter().any(|v| v.code() == code && v.path().as_str() == path)
  }

  /// 指定コードの違反を含むかを返す。
  pub fn has_code(&self, code: ConfigErrorCode) -> bool {
    self.violations.iter().any(|v| v.code() == code)
  }
}

impl fmt::Display for ConfigReport {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for violation in &self.violations {
      writeln!(f, "{violation}")?;
    }
    Ok(())
  }
}
