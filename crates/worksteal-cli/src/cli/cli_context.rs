//! CLI の実行環境（環境変数の有無・`WORKSTEAL_SOCKET`・外部コマンドの検索パス・`HOME`）。試験は値を差し替える。

use std::ffi::OsString;

use worksteal_runtime::{EnvLookup, ProcessEnv};

/// 実行時に読む環境。値は出力へ書かない。
pub struct CliContext<'a> {
  /// 設定の検証が参照する環境変数の有無（値は読まない）。
  pub env: &'a dyn EnvLookup,
  /// `WORKSTEAL_SOCKET`。
  pub socket_env: Option<OsString>,
  /// 外部コマンドを解決する `PATH`。
  pub search_path: OsString,
  /// 子プロセスへ渡す `HOME`。
  pub home: Option<String>,
}

impl CliContext<'static> {
  /// 現在のプロセスの環境から作る。
  pub fn from_process() -> Self {
    Self {
      env: &ProcessEnv,
      socket_env: std::env::var_os("WORKSTEAL_SOCKET"),
      search_path: std::env::var_os("PATH").unwrap_or_default(),
      home: std::env::var("HOME").ok(),
    }
  }
}

impl core::fmt::Debug for CliContext<'_> {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("CliContext").finish_non_exhaustive()
  }
}
