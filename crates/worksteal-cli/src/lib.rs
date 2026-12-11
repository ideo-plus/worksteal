//! `worksteal` のコマンドライン（18 サブコマンド、`lexopt`）。
//!
//! 出力はすべて明示の `std::io::Write` へ書く（`clippy::print_stdout` を `#[allow]` なしで deny に保つ）。
//! 終了コードは 0（成功）・1（ドメインの拒否）・2（設定エラー）・3（実行環境の異常）・64（使い方の誤り）。

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

mod cli;

pub use cli::{
  CheckLevel, CliCommand, CliContext, CliExit, ControlTarget, DoctorCheck, OptionSet, UsageError, parse_command,
  render_launchd_plist, run,
};
