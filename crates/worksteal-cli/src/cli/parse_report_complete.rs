//! `worksteal report-complete`：ワーカーが完了を報告する（世代つき）。

use lexopt::Parser;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--repo <repo> --task <task> --epoch <epoch>`（`--epoch 0` は使い方の誤り）。
pub(crate) fn parse_report_complete(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["socket", "config", "repo", "task", "epoch"], &[])? else {
    return Ok(CliCommand::Help);
  };
  let command = ControlCommand::ReportComplete {
    repo: value_parsers::repo(&set)?,
    task: value_parsers::task(&set)?,
    epoch: value_parsers::epoch(&set)?,
  };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command })
}
