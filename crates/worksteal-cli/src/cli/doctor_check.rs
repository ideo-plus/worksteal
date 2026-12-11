//! `doctor` の点検 1 項目（名前・結果・固定の説明）。

use super::CheckLevel;

/// 点検 1 項目。説明は固定の文面と数値だけで、外部コマンドの出力・パス・秘密は入れない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorCheck {
  /// 項目名（`command:gh`・`orca_repo:<repo>` など）。
  pub name: String,
  /// 結果。
  pub level: CheckLevel,
  /// 固定の説明。
  pub detail: String,
  /// 設定の違反による失敗か（違反だけなら終了コード 2、ほかの失敗があれば 3）。
  pub config_violation: bool,
}

impl DoctorCheck {
  /// 項目を作る。
  pub fn new(name: impl Into<String>, level: CheckLevel, detail: impl Into<String>) -> Self {
    Self { name: name.into(), level, detail: detail.into(), config_violation: false }
  }

  /// 設定の違反として作る（結果は `Fail`）。
  pub fn violation(name: impl Into<String>, detail: impl Into<String>) -> Self {
    Self { name: name.into(), level: CheckLevel::Fail, detail: detail.into(), config_violation: true }
  }
}
