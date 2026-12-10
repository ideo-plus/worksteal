//! 構造化ログの出力形式（`daemon.log_format`）。

/// 構造化ログの出力形式（`daemon.log_format`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
  /// 1 行 1 JSON。
  Json,
  /// 人間向けの整形表示。
  Pretty,
}

impl LogFormat {
  /// YAML 上の綴りと値の対応表。
  pub(crate) const CHOICES: &[(&str, Self)] = &[("json", Self::Json), ("pretty", Self::Pretty)];
}
