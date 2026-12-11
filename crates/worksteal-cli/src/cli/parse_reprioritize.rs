//! `worksteal reprioritize`：タスクの優先度を上書きする。

use lexopt::Parser;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--repo <repo> --task <task> --priority <tier>`。
pub(crate) fn parse_reprioritize(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["socket", "config", "repo", "task", "priority"], &[])? else {
    return Ok(CliCommand::Help);
  };
  let command = ControlCommand::Reprioritize {
    repo: value_parsers::repo(&set)?,
    task: value_parsers::task(&set)?,
    priority: value_parsers::tier(set.required_text("priority")?)?,
  };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command })
}
