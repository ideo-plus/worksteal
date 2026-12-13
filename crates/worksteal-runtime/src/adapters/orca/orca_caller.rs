//! `orca` CLI の呼び出し口（`--from` と `--run` を付ける唯一の場所）。

use std::ffi::OsString;
use std::time::Duration;

use serde_json::Value;

use super::super::exited_output::plain_spec;
use crate::{AbsoluteProgram, BoundedProcessRunner, EnvVarName, ExitedOutput, PortError, PortErrorKind};

const LABEL: &str = "orca";
const MAX_HANDLE_LEN: usize = 128;
const MAX_RUN_ID_LEN: usize = 64;
const MAX_ERROR_CODE_LEN: usize = 64;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
const STDOUT_LIMIT: usize = 8 << 20;

/// worksteal が使う `orca orchestration` の部分コマンド。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OrcaVerb {
  RunCurrent,
  WorkerStart,
  WorkerList,
  WorkerShow,
  WorkerStop,
  TaskList,
  Send,
}

impl OrcaVerb {
  const fn name(self) -> &'static str {
    match self {
      | Self::RunCurrent => "run-current",
      | Self::WorkerStart => "worker-start",
      | Self::WorkerList => "worker-list",
      | Self::WorkerShow => "worker-show",
      | Self::WorkerStop => "worker-stop",
      | Self::TaskList => "task-list",
      | Self::Send => "send",
    }
  }

  /// `--from` を受け付けるか（`worker-list`・`worker-show`・`worker-stop` は受け付けない）。
  const fn takes_from(self) -> bool {
    matches!(self, Self::RunCurrent | Self::WorkerStart | Self::TaskList | Self::Send)
  }

  const fn takes_run(self) -> bool {
    matches!(self, Self::WorkerStart | Self::WorkerList | Self::TaskList)
  }
}

/// `orca` CLI の呼び出し口。呼び出し元ハンドル（`orca.caller_handle`、未決 N2）と Run ID を検証して保持し、
/// 受け付ける部分コマンドにだけ `--from=<handle>`・`--run=<id>` を付ける。
/// 外部の値はすべて `--flag=value` の形で渡し、`-` で始まる値をオプションと解釈させない。
#[derive(Debug, Clone)]
pub struct OrcaCaller {
  program: AbsoluteProgram,
  handle: String,
  run_id: Option<String>,
  env: Vec<(EnvVarName, String)>,
  timeout: Duration,
}

impl OrcaCaller {
  /// 呼び出し口を作る。ハンドルは 1〜128 バイトの空白を含まない表示可能 ASCII で、先頭が `-` でないこと。
  pub fn new(program: AbsoluteProgram, caller_handle: &str, env: Vec<(EnvVarName, String)>) -> Result<Self, PortError> {
    if !Self::is_valid_handle(caller_handle) {
      return Err(PortError::new(PortErrorKind::Rejected, "orca caller handle must be 1..=128 printable ASCII"));
    }
    Ok(Self { program, handle: caller_handle.to_string(), run_id: None, env, timeout: DEFAULT_TIMEOUT })
  }

  /// ハンドルの形の規則（設定 `orca.caller_handle` の検証と共有する）。
  pub fn is_valid_handle(handle: &str) -> bool {
    !handle.is_empty()
      && handle.len() <= MAX_HANDLE_LEN
      && !handle.starts_with('-')
      && handle.bytes().all(|b| b.is_ascii_graphic())
  }

  /// 以後の呼び出しに使う Run ID を設定する（1〜64 文字の ASCII 英数・`_`・`-`、先頭は英数字）。
  pub fn with_run(mut self, run_id: &str) -> Result<Self, PortError> {
    if !Self::valid_run_id(run_id) {
      return Err(PortError::new(
        PortErrorKind::Rejected,
        "orca run id must be 1..=64 ASCII alphanumerics, `_` or `-`",
      ));
    }
    self.run_id = Some(run_id.to_string());
    Ok(self)
  }

  fn valid_run_id(run_id: &str) -> bool {
    run_id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
      && run_id.len() <= MAX_RUN_ID_LEN
      && run_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
  }

  /// 1 回の呼び出しの期限を変える。
  #[must_use]
  pub const fn with_timeout(mut self, timeout: Duration) -> Self {
    self.timeout = timeout;
    self
  }

  /// 呼び出し元ハンドル。
  pub fn caller_handle(&self) -> &str {
    &self.handle
  }

  /// Run ID。
  pub fn run_id(&self) -> Option<&str> {
    self.run_id.as_deref()
  }

  /// `run-current --from=<handle>` で、ハンドルが生きていることを確かめる（launchd 配下の起動時の疎通確認）。
  pub fn verify_caller(&self) -> Result<(), PortError> {
    self.orchestration(OrcaVerb::RunCurrent, Vec::new(), None).map(|_| ())
  }

  /// `run-current` の `runId`（ハンドルに今の Run がなければ `None`）。
  pub fn current_run_id(&self) -> Result<Option<String>, PortError> {
    let result = self.orchestration(OrcaVerb::RunCurrent, Vec::new(), None)?;
    let Some(run_id) = result.get("runId").and_then(Value::as_str) else { return Ok(None) };
    if !Self::valid_run_id(run_id) {
      return Err(error(PortErrorKind::Malformed, "run-current", "invalid run id"));
    }
    Ok(Some(run_id.to_string()))
  }

  /// `orca repo list --json` の `result` を返す。
  pub fn repo_list(&self) -> Result<Value, PortError> {
    let args = ["repo", "list", "--json"].into_iter().map(OsString::from).collect();
    self.invoke(args, None, "repo list", PortErrorKind::Rejected)
  }

  /// `orca bot list --json` の名前の一覧（`doctor` が `lieutenant_bot`・`escalation.target_bot` の存在を確かめる）。
  pub fn bot_names(&self) -> Result<Vec<String>, PortError> {
    let args = ["bot", "list", "--json"].into_iter().map(OsString::from).collect();
    let result = self.invoke(args, None, "bot list", PortErrorKind::Rejected)?;
    let bots = result
      .get("bots")
      .and_then(Value::as_array)
      .ok_or_else(|| error(PortErrorKind::Malformed, "bot list", "missing `bots`"))?;
    Ok(bots.iter().filter_map(|bot| bot.get("name").and_then(Value::as_str)).map(str::to_string).collect())
  }

  /// `doctor` の実機確認 U-1・U-3：この `orca` の `worker-start` が `--from <handle>` と `--worktree path:<path>` を
  /// 受け付けるか（`--help` の文面だけを見る。出力はどこにも書かない）。
  pub fn worker_start_supports_from_and_path(&self) -> Result<bool, PortError> {
    let argv = ["orchestration", "worker-start", "--help"].into_iter().map(OsString::from).collect();
    let spec = plain_spec(&self.program, argv, &self.env, self.timeout, None);
    let output = ExitedOutput::from_outcome(BoundedProcessRunner::run(&spec), LABEL)?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(
      output.code == 0
        && !output.truncated
        && option_mentions(&text, "--from", "<handle>")
        && option_mentions(&text, "--worktree", "path:<path>"),
    )
  }

  /// `orca orchestration <verb> [--from] [--run] <args> --json` を実行し、`ok == true` かつ終了コード 0 のときだけ `result` を返す。
  /// `ok == false` は起動送信なら `StartUnconfirmed`、他は `Rejected`（`error.code` だけを詳細に残す）、起動失敗・期限切れ・JSON でない非 0 終了は `Unavailable`。
  pub(crate) fn orchestration(
    &self,
    verb: OrcaVerb,
    args: Vec<OsString>,
    stdin: Option<Vec<u8>>,
  ) -> Result<Value, PortError> {
    let mut argv = vec![OsString::from("orchestration"), OsString::from(verb.name())];
    if verb.takes_from() {
      argv.push(OsString::from(format!("--from={}", self.handle)));
    }
    if let Some(run_id) = self.run_id.as_deref().filter(|_| verb.takes_run()) {
      argv.push(OsString::from(format!("--run={run_id}")));
    }
    argv.extend(args);
    argv.push(OsString::from("--json"));
    let negative_reply =
      if verb == OrcaVerb::WorkerStart { PortErrorKind::StartUnconfirmed } else { PortErrorKind::Rejected };
    self.invoke(argv, stdin, verb.name(), negative_reply)
  }

  fn invoke(
    &self,
    argv: Vec<OsString>,
    stdin: Option<Vec<u8>>,
    what: &str,
    negative_reply: PortErrorKind,
  ) -> Result<Value, PortError> {
    let mut spec = plain_spec(&self.program, argv, &self.env, self.timeout, None);
    spec.stdin = stdin;
    spec.stdout_limit = STDOUT_LIMIT;
    let output = ExitedOutput::from_outcome(BoundedProcessRunner::run(&spec), LABEL)?;
    if output.truncated {
      return Err(error(PortErrorKind::Malformed, what, "output exceeded the limit"));
    }
    let Ok(envelope) = serde_json::from_slice::<Value>(&output.stdout) else {
      let kind = if output.code == 0 { PortErrorKind::Malformed } else { PortErrorKind::Unavailable };
      return Err(error(kind, what, &format!("stdout is not JSON (exit code {})", output.code)));
    };
    match (envelope.get("ok").and_then(Value::as_bool), output.code) {
      | (Some(true), 0) => Ok(envelope.get("result").cloned().unwrap_or(Value::Null)),
      | (Some(true), _)
        if what == OrcaVerb::WorkerStop.name()
          && envelope.pointer("/result/processAction").and_then(Value::as_str) == Some("stop_unknown") =>
      {
        Ok(envelope.get("result").cloned().unwrap_or(Value::Null))
      },
      | (Some(true), code) => Err(error(PortErrorKind::Unavailable, what, &format!("ok with exit code {code}"))),
      | (Some(false), _) => {
        // worker-start のエラー応答には未起動を証明する項目がない。
        Err(error(negative_reply, what, &error_code(&envelope)))
      },
      | (None, _) => Err(error(PortErrorKind::Malformed, what, "missing `ok`")),
    }
  }
}

/// `error.code` を、短い識別子のときだけ取り出す（メッセージ本文は秘密や作業内容を含みうるので残さない）。
fn error_code(envelope: &Value) -> String {
  envelope
    .pointer("/error/code")
    .and_then(Value::as_str)
    .filter(|code| code.len() <= MAX_ERROR_CODE_LEN && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .unwrap_or("unknown_error")
    .to_string()
}

fn error(kind: PortErrorKind, what: &str, detail: &str) -> PortError {
  PortError::new(kind, &format!("{LABEL} {what}: {detail}"))
}

/// 説明は同じ行の次のオプションで終わる。別の引数の例に含まれる値を受理しない。
fn option_mentions(help: &str, flag: &str, value: &str) -> bool {
  help.lines().any(|line| {
    let mut active = false;
    for word in line.split_whitespace() {
      let word = word.trim_matches(['[', ']', ',']);
      if word.starts_with("--") {
        let (name, arg) = word.split_once('=').unwrap_or((word, ""));
        active = name == flag;
        if active && arg == value {
          return true;
        }
      } else if active && word.split('|').any(|v| v == value) {
        return true;
      }
    }
    false
  })
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use super::OrcaCaller;
  use crate::AbsoluteProgram;

  fn program() -> AbsoluteProgram {
    AbsoluteProgram::new(Path::new("/usr/bin/true")).expect("absolute")
  }

  #[test]
  fn validates_handle_and_run_id() {
    assert!(OrcaCaller::new(program(), "orca_session_id:a52d5163-aa06", Vec::new()).is_ok());
    for bad in ["", "-x", "--from=other", "a b", "ハンドル", &"h".repeat(129)] {
      assert!(OrcaCaller::new(program(), bad, Vec::new()).is_err(), "{bad:?}");
    }
    let caller = OrcaCaller::new(program(), "h", Vec::new()).expect("caller");
    assert!(caller.clone().with_run("run_c9ca7af3b0aa").is_ok());
    for bad in ["", "-run", "run 1", "run/1", "_run"] {
      assert!(caller.clone().with_run(bad).is_err(), "{bad:?}");
    }
  }
}
