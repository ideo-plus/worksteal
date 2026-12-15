//! 観測モードの組み立て口：GitHub・ホスト資源・Orca ワーカーの状態の読み手だけを持つ。`OrcaCliAdapter`・
//! `GitWorktreeAdapter`・`LieutenantNotifier`・`StartGateClient` を持たないので、`PortBundle` を作れず、要求の配送
//! （起動・停止・通知・子作業ツリーの作成・起動の記録）に渡す手段が型の上で無い。`git` は解決もしない。

use std::ffi::OsStr;
use std::time::Duration;

use super::SystemClock;
use super::production_ports::{child_env, fixed_programs, host_monitor, token};
use crate::{
  AbsoluteProgram, GitHubGraphQlAdapter, HostBudgetMonitor, LabelPolicy, ObservationPorts, OrcaStatusReader, RepoId,
  ValidatedConfig,
};

/// 観測モードのアダプタ（所有する）。
pub struct ObserveAdapters {
  github: GitHubGraphQlAdapter<SystemClock>,
  host: HostBudgetMonitor,
  orca: OrcaStatusReader,
}

impl ObserveAdapters {
  /// `gh`・`orca`・`sysctl`・`lsof`（・`heavy-queue`）を `PATH` から絶対パスに固定して組む。`orca` は呼ばない
  /// （`run-current` も呼ばず、`orca.caller_handle` も読まない）。失敗は固定の理由で返す。
  pub fn assemble(config: &ValidatedConfig) -> Result<Self, &'static str> {
    let search = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var("HOME").ok();
    Self::assemble_with(config, &search, home)
  }

  /// `assemble` の本体。`PATH` と `HOME` を引数で受ける（試験は偽のコマンドを置いた検索パスを渡す）。
  pub fn assemble_with(config: &ValidatedConfig, search: &OsStr, home: Option<String>) -> Result<Self, &'static str> {
    let env = child_env(search, home.as_deref());
    let resolve = |name: &str| AbsoluteProgram::resolve(name, search).map_err(|_| "a required command is not on PATH");
    let (lsof, sysctl, _) = fixed_programs(search)?;
    let mut github = GitHubGraphQlAdapter::new(
      resolve("gh")?,
      token(config)?,
      home.clone(),
      Duration::from_secs(config.polling().timeout_sec.get()),
      config.polling().backoff_initial_sec,
      SystemClock,
    );
    for settings in config.repositories() {
      let repo = RepoId::parse(&settings.repo).map_err(|_| "invalid repository")?;
      github = github.with_label_policy(repo, LabelPolicy::from_settings(&settings.priority));
    }
    let orca = OrcaStatusReader::new(resolve("orca")?, env.clone());
    let host = host_monitor(config, (sysctl, lsof), env, home.as_deref(), search)?;
    Ok(Self { github, host, orca })
  }

  /// ループに貸す読み取りのポート。
  pub fn observation(&mut self) -> ObservationPorts<'_> {
    ObservationPorts { github: &mut self.github, host: &mut self.host, orca: &mut self.orca }
  }
}

impl core::fmt::Debug for ObserveAdapters {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("ObserveAdapters").finish_non_exhaustive()
  }
}
