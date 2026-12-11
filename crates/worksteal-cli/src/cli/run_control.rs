//! 制御ソケットへ 1 要求を送り、応答を終了コードへ写す（設計書 §4.3）。

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use worksteal_runtime::{ControlClient, ControlCommand, ControlRequest, ControlResponse, SocketPath};

use super::{CliContext, CliExit, ControlTarget};

/// 要求を送る。成功は `result` を JSON 1 行で `out` へ書いて 0。`verify-epoch` は `verified: true` のときだけ 0
/// （それ以外の成功応答も拒否として 1）。ドメインの拒否は 1、`ConfigInvalid`・`RestartRequired` は 2、
/// 接続できない・期限切れ・版ずれ・`Busy`・`DryRun` などは 3。
pub(crate) fn run_control(
  target: &ControlTarget,
  command: ControlCommand,
  context: &CliContext<'_>,
  out: &mut dyn Write,
  err: &mut dyn Write,
) -> CliExit {
  let socket = match resolve(target, context, err) {
    | Ok(socket) => socket,
    | Err(exit) => return exit,
  };
  let fenced_read = matches!(command, ControlCommand::VerifyEpoch { .. });
  match exchange(&socket, command, err).map(|response| response.outcome) {
    | Ok(Ok(result)) if fenced_read && result.get("verified").and_then(|v| v.as_bool()) != Some(true) => {
      let _ = writeln!(err, "worksteal: the epoch was not verified");
      CliExit::Rejected
    },
    | Ok(Ok(result)) => {
      let _ = writeln!(out, "{result}");
      CliExit::Success
    },
    | Ok(Err(_)) => CliExit::Environment,
    | Err(exit) => exit,
  }
}

/// ソケットを決める。失敗の理由は固定の文面で書く（パスは書かない）。
pub(crate) fn resolve(
  target: &ControlTarget,
  context: &CliContext<'_>,
  err: &mut dyn Write,
) -> Result<SocketPath, CliExit> {
  target.resolve(context.socket_env.as_deref()).inspect_err(|exit| {
    let reason = match exit {
      | CliExit::ConfigError => "daemon.work_dir cannot be read from --config",
      | _ => "no usable control socket: pass --socket <path>, set WORKSTEAL_SOCKET, or pass --config <path>",
    };
    let _ = writeln!(err, "worksteal: {reason}");
  })
}

/// 1 要求を送り、成功の応答（`outcome` は必ず `Ok`）か終了コードを返す。拒否の理由は符号だけを書く。
pub(crate) fn exchange(
  socket: &SocketPath,
  command: ControlCommand,
  err: &mut dyn Write,
) -> Result<ControlResponse, CliExit> {
  let request = ControlRequest { id: request_id(), command };
  match ControlClient::new(socket.clone()).send(&request) {
    | Ok(response @ ControlResponse { outcome: Ok(_), .. }) => Ok(response),
    | Ok(ControlResponse { outcome: Err(code), .. }) => {
      let _ = writeln!(err, "worksteal: rejected: {}", code.as_str());
      Err(CliExit::from_code(code.exit_code()))
    },
    | Err(error) => {
      let _ = writeln!(err, "worksteal: {error}");
      Err(CliExit::Environment)
    },
  }
}

/// 相関 ID（表示可能な ASCII、64 バイト以下）。
fn request_id() -> String {
  let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());
  format!("cli-{}-{nanos}", std::process::id())
}
