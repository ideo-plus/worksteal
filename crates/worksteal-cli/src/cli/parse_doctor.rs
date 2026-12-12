//! `worksteal doctor`：起動の前提を読み取りだけで点検する（設定・外部コマンド・Orca・作業ディレクトリ・DB・launchd）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--config <path> [--json]`。
pub(crate) fn parse_doctor(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config"], &["json"])? else {
    return Ok(CliCommand::Help);
  };
  Ok(CliCommand::Doctor { config: value_parsers::path(&set, "config")?, json: set.flag("json") })
}
