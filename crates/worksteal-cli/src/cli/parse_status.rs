//! `worksteal status`：プール・スロット・タスクの要約（`--offline` はデーモンなしで DB を読み取り専用で読む）。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `[--repo <repo>] [--json] [--offline --config <path>] [--observe | --dry-run]`。`--offline` は `--config` が要り、
/// `--socket` と併用できない。`--observe`・`--dry-run` は `--config` からそのデーモンのソケットを引く（設定の
/// `daemon.effects` より優先。CLI の旗だけで段階を変えて起動したデーモンに届けるため）。
pub(crate) fn parse_status(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) =
    OptionSet::collect(parser, &["socket", "config", "repo"], &["json", "offline", "observe", "dry-run"])?
  else {
    return Ok(CliCommand::Help);
  };
  let offline = set.flag("offline");
  if offline && (set.value("socket").is_some() || set.value("config").is_none()) {
    return Err(UsageError::new("--offline takes --config <path> and no --socket"));
  }
  let chosen = set.flag("observe") || set.flag("dry-run");
  if chosen && (offline || set.value("config").is_none() || set.value("socket").is_some()) {
    return Err(UsageError::new("--observe and --dry-run take --config <path> without --offline or --socket"));
  }
  let mut target = value_parsers::target(&set)?;
  target.effects = chosen.then(|| value_parsers::effects(&set)).transpose()?;
  Ok(CliCommand::Status { target, repo: value_parsers::optional_repo(&set)?, json: set.flag("json"), offline })
}
