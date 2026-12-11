//! 有界サブプロセスの「期限内に終了した」結果だけを取り出す。

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use crate::{AbsoluteProgram, EnvValue, EnvVarName, PortError, PortErrorKind, ProcessOutcome, ProcessSpec};

/// 期限内に終了した子プロセスの出力。起動失敗・期限切れ・シグナル終了は `Unavailable` として作れない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitedOutput {
  /// 終了コード。
  pub code: i32,
  /// 標準出力（上限まで）。
  pub stdout: Vec<u8>,
  /// 標準エラー（上限まで）。
  pub stderr: Vec<u8>,
  /// どちらかの出力が切り詰められた。
  pub truncated: bool,
}

impl ExitedOutput {
  /// 結果を写す。`label` はプログラムの種類だけを書き、引数や出力の本文を入れない。
  pub fn from_outcome(outcome: ProcessOutcome, label: &str) -> Result<Self, PortError> {
    match outcome {
      | ProcessOutcome::Exited { code, stdout, stderr, truncated } => Ok(Self { code, stdout, stderr, truncated }),
      | ProcessOutcome::TimedOut => Err(PortError::new(PortErrorKind::Unavailable, &format!("{label}: timed out"))),
      | ProcessOutcome::Signaled => {
        Err(PortError::new(PortErrorKind::Unavailable, &format!("{label}: killed by signal")))
      },
      | ProcessOutcome::SpawnFailed(kind) => {
        Err(PortError::new(PortErrorKind::Unavailable, &format!("{label}: spawn failed ({kind:?})")))
      },
    }
  }

  /// 終了コード 0 で、出力が切り詰められていないときだけ通す。
  pub fn require_success(self, label: &str) -> Result<Self, PortError> {
    if self.truncated {
      return Err(PortError::new(PortErrorKind::Malformed, &format!("{label}: output exceeded the limit")));
    }
    if self.code != 0 {
      return Err(PortError::new(PortErrorKind::Unavailable, &format!("{label}: exit code {}", self.code)));
    }
    Ok(self)
  }

  /// 標準出力を UTF-8 として借用する。
  pub fn stdout_text(&self, label: &str) -> Result<&str, PortError> {
    std::str::from_utf8(&self.stdout)
      .map_err(|_| PortError::new(PortErrorKind::Malformed, &format!("{label}: stdout is not UTF-8")))
  }
}

/// 平文の環境の許可リストで実行指定を作る。
pub(crate) fn plain_spec(
  program: &AbsoluteProgram,
  args: Vec<OsString>,
  env: &[(EnvVarName, String)],
  timeout: Duration,
  cwd: Option<PathBuf>,
) -> ProcessSpec {
  let mut spec = ProcessSpec::new(program.clone());
  spec.args = args;
  spec.env = env.iter().map(|(name, value)| (name.clone(), EnvValue::Plain(value.clone()))).collect();
  spec.timeout = timeout;
  spec.cwd = cwd;
  spec
}

#[cfg(test)]
mod tests {
  use std::io;

  use super::ExitedOutput;
  use crate::{PortErrorKind, ProcessOutcome};

  #[test]
  fn only_exited_outcomes_become_output() {
    for outcome in
      [ProcessOutcome::TimedOut, ProcessOutcome::Signaled, ProcessOutcome::SpawnFailed(io::ErrorKind::NotFound)]
    {
      let error = ExitedOutput::from_outcome(outcome, "x").expect_err("not exited");
      assert_eq!(error.kind(), PortErrorKind::Unavailable);
    }
    let exited = ProcessOutcome::Exited { code: 2, stdout: b"o".to_vec(), stderr: Vec::new(), truncated: false };
    let output = ExitedOutput::from_outcome(exited, "x").expect("exited");
    assert_eq!(output.code, 2);
    assert_eq!(output.require_success("x").expect_err("non-zero").kind(), PortErrorKind::Unavailable);
  }

  #[test]
  fn truncated_output_is_malformed_even_on_success() {
    let output = ExitedOutput { code: 0, stdout: Vec::new(), stderr: Vec::new(), truncated: true };
    assert_eq!(output.require_success("x").expect_err("truncated").kind(), PortErrorKind::Malformed);
  }
}
