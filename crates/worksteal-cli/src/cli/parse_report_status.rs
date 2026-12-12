//! `worksteal report-status`：ワーカーが状態（PR の作成・禁止操作の可否の問い）を報告する。

use lexopt::Parser;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--repo <repo> --task <task> --epoch <epoch> [--pr <n>] [--request-action <action>]`（N8）。
pub(crate) fn parse_report_status(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let valued = ["socket", "config", "repo", "task", "epoch", "pr", "request-action"];
  let Some(set) = OptionSet::collect(parser, &valued, &[])? else {
    return Ok(CliCommand::Help);
  };
  let command = ControlCommand::ReportStatus {
    repo: value_parsers::repo(&set)?,
    task: value_parsers::task(&set)?,
    epoch: value_parsers::epoch(&set)?,
    pr: value_parsers::pr(&set)?,
    request_action: value_parsers::request_action(&set)?,
  };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command })
}
