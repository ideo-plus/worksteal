//! 観測モードが持つ唯一の Orca の読み手：`orca orchestration worker-show --dispatch=<id> --full --json` だけを組む。
//! 呼び出し元ハンドル（`--from`）も Run（`--run`）も付けない。動詞と引数を外から受ける口を持たない。

use std::ffi::OsString;
use std::time::Duration;

use serde_json::Value;

use super::super::exited_output::plain_spec;
use super::map_worker_show;
use crate::{
  AbsoluteProgram, BoundedProcessRunner, DispatchId, EnvVarName, ExitedOutput, OrcaStatusPort, OrcaStatusSample,
  PortError, PortErrorKind,
};

const LABEL: &str = "orca worker-show";
const TIMEOUT: Duration = Duration::from_secs(60);
const STDOUT_LIMIT: usize = 8 << 20;

/// `worker-show` だけを呼ぶ読み手。
#[derive(Debug, Clone)]
pub struct OrcaStatusReader {
  program: AbsoluteProgram,
  env: Vec<(EnvVarName, String)>,
}

impl OrcaStatusReader {
  /// `orca` の絶対パスと子プロセスの環境変数から作る。
  pub const fn new(program: AbsoluteProgram, env: Vec<(EnvVarName, String)>) -> Self {
    Self { program, env }
  }
}

impl OrcaStatusPort for OrcaStatusReader {
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError> {
    let argv = ["orchestration".to_string(), "worker-show".to_string(), format!("--dispatch={dispatch}")]
      .into_iter()
      .chain(["--full".to_string(), "--json".to_string()])
      .map(OsString::from)
      .collect();
    let mut spec = plain_spec(&self.program, argv, &self.env, TIMEOUT, None);
    spec.stdout_limit = STDOUT_LIMIT;
    let output = ExitedOutput::from_outcome(BoundedProcessRunner::run(&spec), "orca")?;
    let fail = |kind, detail: &str| PortError::new(kind, &format!("{LABEL}: {detail}"));
    if output.truncated {
      return Err(fail(PortErrorKind::Malformed, "output exceeded the limit"));
    }
    let Ok(envelope) = serde_json::from_slice::<Value>(&output.stdout) else {
      let kind = if output.code == 0 { PortErrorKind::Malformed } else { PortErrorKind::Unavailable };
      return Err(fail(kind, "stdout is not JSON"));
    };
    match (envelope.get("ok").and_then(Value::as_bool), output.code) {
      | (Some(true), 0) => Ok(map_worker_show(envelope.get("result").unwrap_or(&Value::Null))),
      | (Some(true), _) => Err(fail(PortErrorKind::Unavailable, "ok with a non-zero exit code")),
      | (Some(false), _) => Err(fail(PortErrorKind::Rejected, "rejected")),
      | (None, _) => Err(fail(PortErrorKind::Malformed, "missing `ok`")),
    }
  }
}
