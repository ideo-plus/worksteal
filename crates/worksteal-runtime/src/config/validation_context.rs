//! 型付き検証の途中状態（収集した違反・正規化エントリ・環境変数参照）。

use super::{ConfigErrorCode, ConfigViolation, EnvLookup, FieldPath};

/// 検証全体で共有する違反の蓄積先と正規化エントリ列。
pub(crate) struct ValidationContext<'e> {
  violations: Vec<ConfigViolation>,
  canonical: Vec<(String, String)>,
  env: &'e dyn EnvLookup,
}

impl<'e> ValidationContext<'e> {
  pub(crate) fn new(env: &'e dyn EnvLookup, violations: Vec<ConfigViolation>) -> Self {
    Self { violations, canonical: Vec::new(), env }
  }

  /// 違反を 1 件記録する。
  pub(crate) fn reject(&mut self, code: ConfigErrorCode, path: FieldPath, message: impl Into<String>) {
    self.violations.push(ConfigViolation::new(code, path, message));
  }

  /// 検証済みフィールドの正規化値を記録する（ハッシュと再読込差分の材料）。
  pub(crate) fn record(&mut self, path: &FieldPath, value: String) {
    self.canonical.push((path.as_str().to_string(), value));
  }

  pub(crate) fn env(&self) -> &'e dyn EnvLookup {
    self.env
  }

  /// 違反があれば `Err` で全件を、なければ正規化エントリ列を返す。
  pub(crate) fn finish(self) -> Result<Vec<(String, String)>, Vec<ConfigViolation>> {
    if self.violations.is_empty() { Ok(self.canonical) } else { Err(self.violations) }
  }
}
