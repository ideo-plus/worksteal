//! `worksteal daemon`：常駐する（設定の検証 → ロック → DB → Orca → 受信口の順に起動する）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--config <path> [--dry-run]`。
pub(crate) fn parse_daemon(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config"], &["dry-run"])? else {
    return Ok(CliCommand::Help);
  };
  Ok(CliCommand::Daemon { config: value_parsers::path(&set, "config")?, dry_run: set.flag("dry-run") })
}
