//! `worksteal complete-task`：タスクを手動で完了させる（核が `AwaitingIssueClose` と `Escalated` で呼び分ける）。

use lexopt::Parser;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--repo <repo> --task <task>`。
pub(crate) fn parse_complete_task(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["socket", "config", "repo", "task"], &[])? else {
    return Ok(CliCommand::Help);
  };
  let command = ControlCommand::CompleteTask { repo: value_parsers::repo(&set)?, task: value_parsers::task(&set)? };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command })
}
