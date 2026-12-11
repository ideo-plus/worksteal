//! `worksteal enqueue`：Issue の組をタスクとして投入する。

use lexopt::Parser;
use worksteal_domain::PriorityTier;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--repo <repo> --issues <n>[,<n>…] [--parent-issue <n>] [--priority <tier>]`（省略の優先度は `normal`）。
pub(crate) fn parse_enqueue(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let valued = ["socket", "config", "repo", "issues", "parent-issue", "priority"];
  let Some(set) = OptionSet::collect(parser, &valued, &[])? else {
    return Ok(CliCommand::Help);
  };
  let priority = set.text("priority")?.map_or(Ok(PriorityTier::Normal), value_parsers::tier)?;
  let command = ControlCommand::Enqueue {
    repo: value_parsers::repo(&set)?,
    issues: value_parsers::issues(&set)?,
    parent_issue: value_parsers::parent_issue(&set)?,
    priority,
  };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command })
}
