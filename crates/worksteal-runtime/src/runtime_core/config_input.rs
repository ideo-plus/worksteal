//! 設定の再読込の入力。

use super::EnvSnapshot;
use crate::ConfigViolation;

/// 再読込は 2 相：核が有界読込を要求し、ドライバが読んだ内容を返す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigInput {
  /// `SIGHUP`・`worksteal reload`。
  ReloadRequested,
  /// 有界読込の結果。
  ConfigRead {
    /// 設定ファイルの内容。
    bytes: Vec<u8>,
    /// 読んだ時点の環境変数名の集合。
    env: EnvSnapshot,
  },
  /// 読めなかった（大きすぎる・入出力の失敗）。
  ConfigReadFailed {
    /// 違反。
    violation: ConfigViolation,
  },
}
