//! `worksteal pause`：割当を止める（`--repo` の省略は全体）。

use lexopt::Parser;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `[--repo <repo>]`。
pub(crate) fn parse_pause(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["socket", "config", "repo"], &[])? else {
    return Ok(CliCommand::Help);
  };
  let command = ControlCommand::Pause { repo: value_parsers::optional_repo(&set)? };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command })
}
