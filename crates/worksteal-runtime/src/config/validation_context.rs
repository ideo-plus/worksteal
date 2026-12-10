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

  /// 検証に合格して記録された `path` の正規化値を返す（節全体の成否に依存しない項目間検査用）。
  pub(crate) fn recorded(&self, path: &FieldPath) -> Option<&str> {
    self.canonical.iter().rev().find(|(recorded, _)| recorded == path.as_str()).map(|(_, value)| value.as_str())
  }

  /// 直前に記録した `path` の正規化値を、意味が同じ字句どうしで一致する正規形に置き換える。
  pub(crate) fn normalize(&mut self, path: &FieldPath, value: String) {
    if let Some(entry) = self.canonical.iter_mut().rev().find(|(recorded, _)| recorded == path.as_str()) {
      entry.1 = value;
    }
  }

  pub(crate) fn env(&self) -> &'e dyn EnvLookup {
    self.env
  }

  /// 違反があれば `Err` で全件を、なければ正規化エントリ列を返す。
  pub(crate) fn finish(self) -> Result<Vec<(String, String)>, Vec<ConfigViolation>> {
    if self.violations.is_empty() { Ok(self.canonical) } else { Err(self.violations) }
  }
}
