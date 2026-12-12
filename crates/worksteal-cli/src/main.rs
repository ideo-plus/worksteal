//! `worksteal` の実行ファイル。引数・環境・標準出力と標準エラーを `worksteal_cli::run` へ渡すだけ。

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::redundant_clone, clippy::unwrap_used, clippy::expect_used))]

use std::process::ExitCode;

use worksteal_cli::CliContext;

fn main() -> ExitCode {
  let context = CliContext::from_process();
  let code = worksteal_cli::run(std::env::args_os().skip(1), &context, &mut std::io::stdout(), &mut std::io::stderr());
  ExitCode::from(code)
}
