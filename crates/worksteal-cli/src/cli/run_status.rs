//! `status`：デーモンへ問い合わせるか、`--offline` で DB を読み取り専用で読む。

use std::io::Write;

use worksteal_runtime::{ControlCommand, OfflineStatus, RepoId, status_text};

use super::run_control::{exchange, resolve};
use super::{CliContext, CliExit, ControlTarget};

/// 要約を `--json` なら JSON 1 行、それ以外は行ごとの文面で `out` へ書く。`flags` は `(json, offline)`。
pub(crate) fn run_status(
  target: &ControlTarget,
  repo: Option<RepoId>,
  (json, offline): (bool, bool),
  context: &CliContext<'_>,
  (out, err): (&mut dyn Write, &mut dyn Write),
) -> CliExit {
  let summary = if offline {
    let Some(config) = &target.config else { return CliExit::Usage };
    match OfflineStatus::read(config, repo.as_ref()) {
      | Ok(Ok(summary)) => summary,
      | Ok(Err(code)) => {
        let _ = writeln!(err, "worksteal: rejected: {}", code.as_str());
        return CliExit::from_code(code.exit_code());
      },
      | Err(outcome) => {
        let _ = err.write_all(outcome.stderr().as_bytes());
        return CliExit::from_code(outcome.exit_code());
      },
    }
  } else {
    let socket = match resolve(target, context, err) {
      | Ok(socket) => socket,
      | Err(exit) => return exit,
    };
    match exchange(&socket, ControlCommand::Status { repo }, err).map(|response| response.outcome) {
      | Ok(Ok(summary)) => summary,
      | Ok(Err(_)) => return CliExit::Environment,
      | Err(exit) => return exit,
    }
  };
  let written = if json { writeln!(out, "{summary}") } else { out.write_all(status_text(&summary).as_bytes()) };
  CliExit::Success.after_write(written)
}
