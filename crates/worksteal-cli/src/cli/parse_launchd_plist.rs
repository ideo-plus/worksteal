//! `worksteal launchd-plist`：launchd の plist を標準出力へ書く（秘密は書かない）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--config <path> --binary <abs path> --path <PATH>`。設定とバイナリは絶対パスでなければ使い方の誤り。`--path` は
/// 必須（既定の系統のパスでは `orca`・`gh` を解決できず本番のデーモンが起動しない。REV47-012）。3 つの値のどれかが
/// 制御文字（改行・NUL・U+0001〜U+001F など）を含めば、XML 1.0 として不正な plist になるので使い方の誤り（REV47-003）。
pub(crate) fn parse_launchd_plist(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config", "binary", "path"], &[])? else {
    return Ok(CliCommand::Help);
  };
  let config = value_parsers::path(&set, "config")?;
  let binary = value_parsers::path(&set, "binary")?;
  if !config.is_absolute() || !binary.is_absolute() {
    return Err(UsageError::new("--config and --binary must be absolute paths"));
  }
  let path = set.required_text("path")?.to_string();
  if path.is_empty() {
    return Err(UsageError::new("--path must not be empty"));
  }
  let controlled = [config.as_os_str(), binary.as_os_str()]
    .into_iter()
    .any(|value| value.to_string_lossy().chars().any(super::render_launchd_plist::invalid_xml_char))
    || path.chars().any(super::render_launchd_plist::invalid_xml_char);
  if controlled {
    return Err(UsageError::new("--config, --binary and --path must not contain control characters"));
  }
  Ok(CliCommand::LaunchdPlist { config, binary, path })
}
