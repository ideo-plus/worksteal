//! `worksteal confirm-not-started`：運用者が外部確認のうえ 1 件ずつ未起動を確定する（Issue #73 案 1a）。

use lexopt::Parser;
use worksteal_runtime::IdempotencyKey;

use super::value_parsers;
use super::{CliCommand, OptionSet, UsageError};

/// `--config <path> --key <idempotency-key> [--dry-run] [--json]`。
/// 全件一括のワイルドカード確認（`--all` や `*` を含むキー）は一切受け付けない。
pub(crate) fn parse_confirm_not_started(parser: &mut Parser) -> Result<CliCommand, UsageError> {
  let Some(set) = OptionSet::collect(parser, &["config", "key"], &["dry-run", "json"])? else {
    return Ok(CliCommand::Help);
  };
  let config = value_parsers::path(&set, "config")?;
  let raw_key = set.required("key")?.to_str().ok_or_else(|| UsageError::new("`--key` must be valid UTF-8"))?;
  if raw_key.contains('*') || raw_key.contains('?') {
    return Err(UsageError::new("`--key` must specify a single idempotency key without wildcards"));
  }
  let key = IdempotencyKey::parse(raw_key).map_err(|_| UsageError::new("invalid `--key` idempotency key"))?;
  Ok(CliCommand::ConfirmNotStarted { config, key, dry_run: set.flag("dry-run"), json: set.flag("json") })
}
