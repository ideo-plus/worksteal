//! 有効な設定からリポジトリごとの値を引く。

use super::{CommitSink, RuntimeCore};
use crate::{RepoId, RepositorySettings};

/// `allowed_agents` にこの名前があるプールは `claude-start-gate` の対象。
const GATED_AGENT: &str = "claude";

impl<S: CommitSink> RuntimeCore<S> {
  /// リポジトリの設定。
  pub(super) fn settings(&self, repo: &RepoId) -> Option<&RepositorySettings> {
    self.config.current().repositories().iter().find(|settings| settings.repo == repo.as_str())
  }

  /// 起動前ゲートの対象か（`orca.start_gate_command` があり、`allowed_agents` に `claude` を含む）。
  pub(super) fn is_gated(&self, repo: &RepoId) -> bool {
    self.config.current().orca().start_gate_command.is_some()
      && self.settings(repo).is_some_and(|settings| settings.allowed_agents.iter().any(|agent| agent == GATED_AGENT))
  }

  /// 設定にあるリポジトリ（記述順）。
  pub(super) fn configured_repos(&self) -> Vec<RepoId> {
    self.config.current().repositories().iter().filter_map(|settings| RepoId::parse(&settings.repo).ok()).collect()
  }
}
