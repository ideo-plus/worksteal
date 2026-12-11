//! `worksteal validate-config`：設定ファイルを検証し、全違反を出す（DB もソケットも開かない）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--config <path> [--json] [--production]`。
pub(crate) fn parse_validate_config(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config"], &["json", "production"])? else {
    return Ok(CliCommand::Help);
  };
  Ok(CliCommand::ValidateConfig {
    config: value_parsers::path(&set, "config")?,
    json: set.flag("json"),
    production: set.flag("production"),
  })
}
