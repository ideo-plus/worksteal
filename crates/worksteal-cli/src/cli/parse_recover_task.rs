//! `worksteal recover-task`：`Escalated` のタスクを回復する（`recover_task`）。

use lexopt::Parser;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--repo <repo> --task <task>`。
pub(crate) fn parse_recover_task(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["socket", "config", "repo", "task"], &[])? else {
    return Ok(CliCommand::Help);
  };
  let command = ControlCommand::RecoverTask { repo: value_parsers::repo(&set)?, task: value_parsers::task(&set)? };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command })
}
