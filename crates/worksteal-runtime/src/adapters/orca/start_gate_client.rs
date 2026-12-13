//! `claude-start-gate` の呼び出し（`check` と `record-start`）。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::time::Duration;

use super::super::exited_output::plain_spec;
use super::{RepoDisplayNames, classify_gate_denial};
use crate::{
  AbsoluteProgram, BoundedProcessRunner, EnvVarName, ExitedOutput, GateDenial, PortError, PortErrorKind, RepoId,
  StartGateVerdict,
};

const TIMEOUT: Duration = Duration::from_secs(30);
const OUTPUT_LIMIT: usize = 64 * 1024;

/// `claude-start-gate` の呼び出し口。`--repo` には Orca のリポジトリ表示名を渡す（ゲートは表示名で数える）。
/// 表示名を引けなかったリポジトリは、`check` が常に `Denied(GateFailed)`、`record_start` が `Rejected` になる。
#[derive(Debug, Clone)]
pub struct StartGateClient {
  program: AbsoluteProgram,
  env: Vec<(EnvVarName, String)>,
  timeout: Duration,
  display_names: BTreeMap<RepoId, String>,
  names: RepoDisplayNames,
}

impl StartGateClient {
  /// 呼び出し口を作る。`env` は子プロセスへ渡す許可リスト。
  pub const fn new(program: AbsoluteProgram, env: Vec<(EnvVarName, String)>) -> Self {
    Self { program, env, timeout: TIMEOUT, display_names: BTreeMap::new(), names: RepoDisplayNames::empty() }
  }

  /// `orca repo list` の全表示名写像を保持する（設定削除後の `record-start` でも `orca_repo_id` から引けるようにする）。
  #[must_use]
  pub fn with_display_names(mut self, names: RepoDisplayNames) -> Self {
    self.names = names;
    self
  }

  /// `repo` の表示名を `orca_repo_id` から引いて登録する。引けなければ登録しない（安全側の `GateFailed`）。
  #[must_use]
  pub fn with_repo(mut self, repo: RepoId, orca_repo_id: &str, names: &RepoDisplayNames) -> Self {
    if let Some(name) = names.display_name(orca_repo_id) {
      self.display_names.insert(repo, name.to_string());
    }
    self
  }

  /// `claude-start-gate check --repo <表示名>`。
  pub fn check(&self, repo: &RepoId) -> StartGateVerdict {
    let Some(name) = self.display_names.get(repo) else { return StartGateVerdict::Denied(GateDenial::GateFailed) };
    classify_gate_denial(&BoundedProcessRunner::run(&self.spec("check", name)))
  }

  /// `claude-start-gate record-start --repo <表示名>`。
  pub fn record_start(&self, repo: &RepoId) -> Result<(), PortError> {
    self.record_start_for(repo, None)
  }

  /// `orca_repo_id` が分かれば一覧写像を優先し、なければ登録済みの `repo` 表示名で `record-start` を呼ぶ。
  pub fn record_start_for(&self, repo: &RepoId, orca_repo_id: Option<&str>) -> Result<(), PortError> {
    let name = orca_repo_id
      .and_then(|id| self.names.display_name(id))
      .or_else(|| self.display_names.get(repo).map(String::as_str));
    let Some(name) = name else {
      return Err(PortError::new(PortErrorKind::Rejected, "start gate: repository has no Orca display name"));
    };
    let outcome = BoundedProcessRunner::run(&self.spec("record-start", name));
    ExitedOutput::from_outcome(outcome, "claude-start-gate")?
      .require_success("claude-start-gate record-start")
      .map(|_| ())
  }

  fn spec(&self, command: &str, display_name: &str) -> crate::ProcessSpec {
    let args = [command, "--repo", display_name].into_iter().map(OsString::from).collect();
    let mut spec = plain_spec(&self.program, args, &self.env, self.timeout, None);
    spec.stdout_limit = OUTPUT_LIMIT;
    spec.stderr_limit = OUTPUT_LIMIT;
    spec
  }
}
