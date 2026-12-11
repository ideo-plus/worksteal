//! 有界サブプロセス実行の指定。

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use super::{AbsoluteProgram, EnvValue};
use crate::EnvVarName;

/// 有界サブプロセス実行の指定。親の環境は引き継がず、`env` の許可リストだけを渡す。
/// 秘密を含みうるので `Debug` を実装しない。
pub struct ProcessSpec {
  /// 実行ファイル。
  pub program: AbsoluteProgram,
  /// 引数。
  pub args: Vec<OsString>,
  /// 子プロセスに渡す環境変数（これ以外は渡さない）。
  pub env: Vec<(EnvVarName, EnvValue)>,
  /// 作業ディレクトリ（`None` なら親と同じ）。
  pub cwd: Option<PathBuf>,
  /// 標準入力へ書くバイト列（`None` なら空の入力）。
  pub stdin: Option<Vec<u8>>,
  /// 総時間の上限。
  pub timeout: Duration,
  /// 標準出力を保持する上限バイト数。
  pub stdout_limit: usize,
  /// 標準エラーを保持する上限バイト数。
  pub stderr_limit: usize,
}

impl ProcessSpec {
  /// 既定の総時間（30 秒）。
  pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
  /// 既定の出力上限（1 MiB）。
  pub const DEFAULT_OUTPUT_LIMIT: usize = 1 << 20;

  /// 引数・環境・入力なし、既定の上限で指定を作る。
  pub const fn new(program: AbsoluteProgram) -> Self {
    Self {
      program,
      args: Vec::new(),
      env: Vec::new(),
      cwd: None,
      stdin: None,
      timeout: Self::DEFAULT_TIMEOUT,
      stdout_limit: Self::DEFAULT_OUTPUT_LIMIT,
      stderr_limit: Self::DEFAULT_OUTPUT_LIMIT,
    }
  }
}
