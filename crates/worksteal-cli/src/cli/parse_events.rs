//! `worksteal events`：監査表をデーモンなしで読み取り専用で読む。

use lexopt::Parser;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// 既定の件数。
const DEFAULT_LIMIT: u32 = 100;
/// 件数の上限。
const MAX_LIMIT: u32 = 10_000;

/// `--config <path> [--since <id>] [--limit <n>] [--json]`。
pub(crate) fn parse_events(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config", "since", "limit"], &["json"])? else {
    return Ok(CliCommand::Help);
  };
  let text = |name: &str| set.value(name).map(|value| value.to_str().ok_or(UsageError::new("values must be UTF-8")));
  let since = text("since")
    .transpose()?
    .map(|value| value.parse::<i64>().ok().filter(|n| *n >= 0).ok_or(UsageError::new("--since takes an event id")))
    .transpose()?;
  let limit = match text("limit").transpose()? {
    | Some(value) => {
      let n = u32::try_from(value_parsers::number(value)?).unwrap_or(MAX_LIMIT);
      if n > MAX_LIMIT {
        return Err(UsageError::new("--limit must be at most 10000"));
      }
      n
    },
    | None => DEFAULT_LIMIT,
  };
  Ok(CliCommand::Events { config: value_parsers::path(&set, "config")?, since, limit, json: set.flag("json") })
}
