//! `doctor` の点検結果の重さ。

/// 点検 1 項目の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckLevel {
  /// 問題なし。
  Ok,
  /// 起動は妨げないが確認が要る（未作成の DB、launchd 未登録など）。
  Warn,
  /// 起動できない・安全でない。
  Fail,
}

impl CheckLevel {
  /// 出力の語。
  pub const fn as_str(self) -> &'static str {
    match self {
      | Self::Ok => "ok",
      | Self::Warn => "warn",
      | Self::Fail => "fail",
    }
  }
}
