//! `worksteal status`：プール・スロット・タスクの要約（`--offline` はデーモンなしで DB を読み取り専用で読む）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `[--repo <repo>] [--json] [--offline --config <path>]`。`--offline` は `--config` が要り、`--socket` と併用できない。
pub(crate) fn parse_status(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["socket", "config", "repo"], &["json", "offline"])? else {
    return Ok(CliCommand::Help);
  };
  let offline = set.flag("offline");
  if offline && (set.value("socket").is_some() || set.value("config").is_none()) {
    return Err(UsageError::new("--offline takes --config <path> and no --socket"));
  }
  Ok(CliCommand::Status {
    target: value_parsers::target(&set)?,
    repo: value_parsers::optional_repo(&set)?,
    json: set.flag("json"),
    offline,
  })
}
