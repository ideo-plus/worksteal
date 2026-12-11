//! `worksteal launchd-plist`：launchd の plist を標準出力へ書く（秘密は書かない）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--config <path> --binary <abs path> [--path <PATH>]`。設定とバイナリは絶対パスでなければ使い方の誤り。
pub(crate) fn parse_launchd_plist(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config", "binary", "path"], &[])? else {
    return Ok(CliCommand::Help);
  };
  let config = value_parsers::path(&set, "config")?;
  let binary = value_parsers::path(&set, "binary")?;
  if !config.is_absolute() || !binary.is_absolute() {
    return Err(UsageError::new("--config and --binary must be absolute paths"));
  }
  let path = set.text("path")?.map(str::to_string);
  if path.as_deref().is_some_and(str::is_empty) {
    return Err(UsageError::new("--path must not be empty"));
  }
  Ok(CliCommand::LaunchdPlist { config, binary, path })
}
