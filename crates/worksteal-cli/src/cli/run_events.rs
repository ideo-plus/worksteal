//! `events`：DB の監査表を読み取り専用で読み、1 行ずつ書く。

use std::io::Write;
use std::path::Path;

use worksteal_runtime::OfflineEvents;

use super::CliExit;

/// 監査行を `--json` なら JSON 1 行ずつ、それ以外は `id commit_seq occurred_at event_type repo task epoch summary` の
/// 行で `out` へ書く。DB がまだ無ければ標準エラーにその旨を書いて 0。
pub(crate) fn run_events(
  config: &Path,
  (since, limit): (Option<i64>, u32),
  json: bool,
  (out, err): (&mut dyn Write, &mut dyn Write),
) -> CliExit {
  let rows = match OfflineEvents::read(config, since, limit) {
    | Ok(Some(rows)) => rows,
    | Ok(None) => {
      let _ = writeln!(err, "worksteal: the database has not been created yet; no events");
      return CliExit::Success;
    },
    | Err(outcome) => {
      let _ = err.write_all(outcome.stderr().as_bytes());
      return CliExit::from_code(outcome.exit_code());
    },
  };
  let dash = |value: Option<String>| value.unwrap_or_else(|| "-".to_string());
  for row in rows {
    let written = if json {
      writeln!(out, "{}", row.to_json())
    } else {
      writeln!(
        out,
        "{} {} {} {} {} {} {} {}",
        row.id,
        row.commit_seq,
        row.occurred_at,
        row.event_type,
        dash(row.repo),
        dash(row.task),
        dash(row.epoch.map(|e| e.to_string())),
        row.summary
      )
    };
    if written.is_err() {
      return CliExit::Success.after_write(written);
    }
  }
  CliExit::Success
}
