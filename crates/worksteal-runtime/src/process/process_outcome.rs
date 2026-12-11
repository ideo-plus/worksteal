//! 有界サブプロセス実行の結果。

use std::io;

/// 有界サブプロセス実行の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessOutcome {
  /// 期限内に終了し、出力も読み切った。
  Exited {
    /// 終了コード。
    code: i32,
    /// 標準出力（上限まで）。
    stdout: Vec<u8>,
    /// 標準エラー（上限まで）。
    stderr: Vec<u8>,
    /// どちらかの出力が上限を超えて切り詰められた、または読み取りに失敗した。
    truncated: bool,
  },
  /// シグナルで終了した。
  Signaled,
  /// 期限を過ぎた（子が終わらなかった、または子孫が出力か入力を開いたままだった）。プロセスグループを止めて回収済み。
  TimedOut,
  /// 起動できなかった、標準入力の書き込みを始められなかった、または待機に失敗した。
  SpawnFailed(io::ErrorKind),
}
