//! 構造化ログの出力レベル（`daemon.log_level`）。

/// 構造化ログの出力レベル（`daemon.log_level`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
  /// エラーのみ。
  Error,
  /// 警告以上。
  Warn,
  /// 情報以上。
  Info,
  /// デバッグ以上。
  Debug,
  /// すべて。
  Trace,
}

impl LogLevel {
  /// YAML 上の綴りと値の対応表。
  pub(crate) const CHOICES: &[(&str, Self)] = &[
    ("error", Self::Error),
    ("warn", Self::Warn),
    ("info", Self::Info),
    ("debug", Self::Debug),
    ("trace", Self::Trace),
  ];
}
