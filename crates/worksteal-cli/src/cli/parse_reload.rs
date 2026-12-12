//! `worksteal reload`：設定ファイルを読み直させる（原子的な再読込）。

use lexopt::Parser;
use worksteal_runtime::ControlCommand;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// 引数なし（ソケットの指定だけ）。
pub(crate) fn parse_reload(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["socket", "config"], &[])? else {
    return Ok(CliCommand::Help);
  };
  Ok(CliCommand::Control { target: value_parsers::target(&set)?, command: ControlCommand::Reload })
}
