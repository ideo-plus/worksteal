//! 解析したサブコマンドを実行し、終了コードを返す。

use std::ffi::OsString;
use std::io::Write;

use worksteal_runtime::DaemonProcess;

use super::run_acknowledge_orca_run::run_acknowledge_orca_run;
use super::run_confirm_not_started::run_confirm_not_started;
use super::run_control::run_control;
use super::run_doctor::run_doctor;
use super::run_events::run_events;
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
    | CliCommand::Help => CliExit::Success.after_write(out.write_all(USAGE.as_bytes())),
    | CliCommand::Version => CliExit::Success.after_write(writeln!(out, "{}", version_line())),
    | CliCommand::Daemon { config, effects } => {
      CliExit::from_code(DaemonProcess::new(&config, effects).run_with_writer(err))
    },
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
    | CliCommand::ConfirmNotStarted { config, key, dry_run, json } => {
      run_confirm_not_started(&config, &key, (dry_run, json), (out, err))
    },
    | CliCommand::Events { config, since, limit, json } => run_events(&config, (since, limit), json, (out, err)),
  }
}

/// `worksteal <version>`。git の中でビルドしたときは ` (<commit>)` を添える。
fn version_line() -> String {
  match option_env!("WORKSTEAL_BUILD_COMMIT") {
    | Some(commit) => format!("worksteal {} ({commit})", env!("CARGO_PKG_VERSION")),
    | None => format!("worksteal {}", env!("CARGO_PKG_VERSION")),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Closed;
  impl Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
      Err(std::io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> std::io::Result<()> {
      Ok(())
    }
  }

  #[test]
  fn help_reports_a_closed_output_and_daemon_diagnostics_use_the_supplied_writer() {
    let context = CliContext::from_process();
    let mut err = Vec::new();
    assert_eq!(run([OsString::from("--help")], &context, &mut Closed, &mut err), 3);
    let args = ["daemon", "--config", "/dev/null"].map(OsString::from);
    assert_eq!(run(args, &context, &mut Vec::new(), &mut err), 2);
    let log = String::from_utf8(err).expect("structured diagnostics");
    assert!(log.contains("daemon_starting") && log.contains("startup_failed"), "{log}");
  }

  #[test]
  fn version_flags_print_package_version_and_report_closed_output() {
    let context = CliContext::from_process();
    let expected = match option_env!("WORKSTEAL_BUILD_COMMIT") {
      | Some(commit) => format!("worksteal {} ({commit})\n", env!("CARGO_PKG_VERSION")),
      | None => format!("worksteal {}\n", env!("CARGO_PKG_VERSION")),
    };
    for flag in ["--version", "-V"] {
      let mut out = Vec::new();
      let mut err = Vec::new();
      assert_eq!(run([OsString::from(flag)], &context, &mut out, &mut err), 0);
      assert_eq!(String::from_utf8(out).expect("utf-8"), expected);
      assert!(err.is_empty());
      assert_eq!(run([OsString::from(flag)], &context, &mut Closed, &mut Vec::new()), 3);
    }
  }
}
