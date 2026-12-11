//! 先頭の位置引数でサブコマンドを選び、そのファイルの解析へ渡す。

use std::ffi::OsString;

use lexopt::{Arg, Parser};

use super::parse_complete_task::parse_complete_task;
use super::parse_daemon::parse_daemon;
use super::parse_doctor::parse_doctor;
use super::parse_enqueue::parse_enqueue;
use super::parse_exclude::parse_exclude;
use super::parse_launchd_plist::parse_launchd_plist;
use super::parse_pause::parse_pause;
use super::parse_recover_task::parse_recover_task;
use super::parse_reload::parse_reload;
use super::parse_report_complete::parse_report_complete;
use super::parse_report_status::parse_report_status;
use super::parse_reprioritize::parse_reprioritize;
use super::parse_resume::parse_resume;
use super::parse_status::parse_status;
use super::parse_unexclude::parse_unexclude;
use super::parse_validate_config::parse_validate_config;
use super::parse_verify_epoch::parse_verify_epoch;
use super::{CliCommand, UsageError};

type SubcommandParser = fn(&mut Parser) -> Result<CliCommand, UsageError>;

const SUBCOMMANDS: [(&str, SubcommandParser); 17] = [
  ("daemon", parse_daemon),
  ("enqueue", parse_enqueue),
  ("exclude", parse_exclude),
  ("unexclude", parse_unexclude),
  ("reprioritize", parse_reprioritize),
  ("complete-task", parse_complete_task),
  ("recover-task", parse_recover_task),
  ("pause", parse_pause),
  ("resume", parse_resume),
  ("reload", parse_reload),
  ("status", parse_status),
  ("verify-epoch", parse_verify_epoch),
  ("report-complete", parse_report_complete),
  ("report-status", parse_report_status),
  ("validate-config", parse_validate_config),
  ("doctor", parse_doctor),
  ("launchd-plist", parse_launchd_plist),
];

/// 引数（プログラム名を除く）を解析する。
pub fn parse_command<I: IntoIterator<Item = OsString>>(args: I) -> Result<CliCommand, UsageError> {
  let mut parser = Parser::from_args(args);
  let name = match parser.next()? {
    | Some(Arg::Value(name)) => name,
    | Some(Arg::Short('h') | Arg::Long("help")) => return Ok(CliCommand::Help),
    | Some(_) => return Err(UsageError::new("unknown option")),
    | None => return Err(UsageError::new("a subcommand is required")),
  };
  let parse = SUBCOMMANDS
    .iter()
    .find(|(known, _)| name.to_str() == Some(*known))
    .map(|(_, parse)| *parse)
    .ok_or(UsageError::new("unknown subcommand"))?;
  parse(&mut parser)
}

#[cfg(test)]
mod tests {
  use std::ffi::OsString;

  use super::{SUBCOMMANDS, parse_command};
  use crate::CliCommand;

  fn parse(args: &[&str]) -> Result<CliCommand, crate::UsageError> {
    parse_command(args.iter().map(OsString::from))
  }

  #[test]
  fn every_subcommand_answers_help_and_rejects_unknown_options() {
    for (name, _) in SUBCOMMANDS {
      assert_eq!(parse(&[name, "--help"]), Ok(CliCommand::Help), "{name}");
      assert!(parse(&[name, "--no-such-option"]).is_err(), "{name}");
      assert!(parse(&[name, "positional"]).is_err(), "{name}");
    }
    assert_eq!(parse(&["--help"]), Ok(CliCommand::Help));
    assert_eq!(parse(&["-h"]), Ok(CliCommand::Help));
    assert!(parse(&[]).is_err());
    assert!(parse(&["no-such-command"]).is_err());
    assert!(parse(&["--socket", "/s"]).is_err());
  }
}
