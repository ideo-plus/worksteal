//! CLI の終了コード（設計書 §4.3）。

/// 終了コードの区分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliExit {
  /// 0：成功。
  Success,
  /// 1：ドメインの拒否（`StaleEpoch` など）。
  Rejected,
  /// 2：設定エラー。
  ConfigError,
  /// 3：実行環境の異常（デーモン不在・期限切れ・版ずれ・DB の異常など）。
  Environment,
  /// 64：使い方の誤り。
  Usage,
}

impl CliExit {
  /// 表示の書き込みに失敗した場合は実行環境エラーを返す。
  pub(crate) fn after_write(self, result: std::io::Result<()>) -> Self {
    result.map_or(Self::Environment, |()| self)
  }

  /// プロセスの終了コード。
  pub const fn code(self) -> u8 {
    match self {
      | Self::Success => 0,
      | Self::Rejected => 1,
      | Self::ConfigError => 2,
      | Self::Environment => 3,
      | Self::Usage => 64,
    }
  }

  /// デーモン・制御ソケットの終了コードから区分を引く（知らない値は安全側の 3）。
  pub const fn from_code(code: u8) -> Self {
    match code {
      | 0 => Self::Success,
      | 1 => Self::Rejected,
      | 2 => Self::ConfigError,
      | 64 => Self::Usage,
      | _ => Self::Environment,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::CliExit;

  #[test]
  fn codes_round_trip_and_unknown_codes_are_environment_failures() {
    for exit in [CliExit::Success, CliExit::Rejected, CliExit::ConfigError, CliExit::Environment, CliExit::Usage] {
      assert_eq!(CliExit::from_code(exit.code()), exit);
    }
    assert_eq!([0, 1, 2, 3, 64].map(|c| CliExit::from_code(c).code()), [0, 1, 2, 3, 64]);
    assert_eq!(CliExit::from_code(9), CliExit::Environment);
  }
}
