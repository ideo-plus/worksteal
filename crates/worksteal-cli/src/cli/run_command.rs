//! 解析したサブコマンドを実行し、終了コードを返す。

use std::ffi::OsString;
use std::io::Write;

use worksteal_runtime::DaemonProcess;

use super::run_acknowledge_orca_run::run_acknowledge_orca_run;
use super::run_control::run_control;
use super::run_doctor::run_doctor;
use super::run_launchd_plist::run_launchd_plist;
use super::run_status::run_status;
use super::run_validate_config::run_validate_config;
use super::usage_text::{HINT, USAGE};
use super::{CliCommand, CliContext, CliExit, parse_command};

/// 引数（プログラム名を除く）を解析して実行する。出力は `out`・`err` だけへ書く。
pub fn run<I: IntoIterator<Item = OsString>>(
  args: I,
  context: &CliContext<'_>,
  out: &mut dyn Write,
  err: &mut dyn Write,
) -> u8 {
  match parse_command(args) {
    | Ok(command) => execute(command, context, out, err).code(),
    | Err(error) => {
      let _ = writeln!(err, "worksteal: {error}");
      let _ = writeln!(err, "{HINT}");
      CliExit::Usage.code()
    },
  }
}

fn execute(command: CliCommand, context: &CliContext<'_>, out: &mut dyn Write, err: &mut dyn Write) -> CliExit {
  match command {
    | CliCommand::Help => {
      let _ = out.write_all(USAGE.as_bytes());
      CliExit::Success
    },
    | CliCommand::Daemon { config, dry_run } => CliExit::from_code(DaemonProcess::new(&config, dry_run).run()),
    | CliCommand::Control { target, command } => run_control(&target, command, context, out, err),
    | CliCommand::Status { target, repo, json, offline } => {
      run_status(&target, repo, (json, offline), context, (out, err))
    },
    | CliCommand::ValidateConfig { config, json, production } => {
      run_validate_config(&config, (json, production), context, (out, err))
    },
    | CliCommand::Doctor { config, json } => run_doctor(&config, json, context, out),
    | CliCommand::LaunchdPlist { config, binary, path } => run_launchd_plist(&config, &binary, &path, out, err),
    | CliCommand::AcknowledgeOrcaRun { config, json } => run_acknowledge_orca_run(&config, json, context, (out, err)),
  }
}
