//! `worksteal acknowledge-orca-run`：デーモンを止めた状態で、Orca の Run の切り替えを受け入れる（REV47-001）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--config <path> [--json]`。
pub(crate) fn parse_acknowledge_orca_run(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config"], &["json"])? else {
    return Ok(CliCommand::Help);
  };
  Ok(CliCommand::AcknowledgeOrcaRun { config: value_parsers::path(&set, "config")?, json: set.flag("json") })
}
