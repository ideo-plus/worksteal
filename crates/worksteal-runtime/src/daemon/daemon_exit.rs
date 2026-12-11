//! 常駐ループの終わり方。

/// `DaemonRunner::run` の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonExit {
  /// 停止の要求で止まった（終了コード 0）。
  Stopped,
  /// 核の確定に失敗した（DB から復元するため止まる。終了コード 3、launchd が再起動する）。
  Fatal,
}

impl DaemonExit {
  /// 終了コード。
  pub const fn exit_code(self) -> u8 {
    match self {
      | Self::Stopped => 0,
      | Self::Fatal => 3,
    }
  }
}
