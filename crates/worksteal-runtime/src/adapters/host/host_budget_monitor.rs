//! `HostBudgetPort` の実装（`sysctl`・`lsof`）。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::exited_output::plain_spec;
use super::{parse_kern_num_files, probe_worktree_processes_many};
use crate::{
  AbsoluteProgram, ActivityProbe, BoundedProcessRunner, EnvVarName, ExitedOutput, HostBudgetPort, HostBudgetSample,
  PortError, WorktreeActivity, WorktreePath,
};

const SYSCTL_TIMEOUT: Duration = Duration::from_secs(5);
const LSOF_TIMEOUT: Duration = Duration::from_secs(10);
const SYSCTL_STDOUT_LIMIT: usize = 256;

/// ホスト資源と作業ツリーの活動を読む `HostBudgetPort` の実装。
///
/// 取得に失敗したとき `sample_budget` は `Err` を返し、上限値への置き換えは核が行う（アダプタは値を作らない）。
/// `probe_activities` は `lsof` の失敗をプロセスなしに倒して別に返す。
#[derive(Debug, Clone)]
pub struct HostBudgetMonitor {
  sysctl: AbsoluteProgram,
  lsof: AbsoluteProgram,
  env: Vec<(EnvVarName, String)>,
}

impl HostBudgetMonitor {
  /// macOS の `sysctl` の絶対パス。
  pub const SYSCTL_PATH: &str = "/usr/sbin/sysctl";
  /// macOS の `lsof` の絶対パス。
  pub const LSOF_PATH: &str = "/usr/sbin/lsof";

  /// 監視を作る。`env` は子プロセスへ渡す許可リスト。
  pub const fn new(sysctl: AbsoluteProgram, lsof: AbsoluteProgram, env: Vec<(EnvVarName, String)>) -> Self {
    Self { sysctl, lsof, env }
  }

  fn sample_kern_num_files(&self) -> Result<worksteal_domain::Permille, PortError> {
    let args = ["-n", "kern.num_files", "kern.maxfiles"].into_iter().map(OsString::from).collect();
    let mut spec = plain_spec(&self.sysctl, args, &self.env, SYSCTL_TIMEOUT, None);
    spec.stdout_limit = SYSCTL_STDOUT_LIMIT;
    spec.stderr_limit = SYSCTL_STDOUT_LIMIT;
    let output = ExitedOutput::from_outcome(BoundedProcessRunner::run(&spec), "sysctl")?;
    if output.truncated {
      return Err(PortError::new(crate::PortErrorKind::Malformed, "sysctl: output exceeded the limit"));
    }
    parse_kern_num_files(output.code, &output.stdout, &output.stderr)
  }
}

impl HostBudgetPort for HostBudgetMonitor {
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError> {
    Ok(HostBudgetSample { kern_num_files_ratio: self.sample_kern_num_files()? })
  }

  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError> {
    let ActivityProbe { mut activities, process_scan_failure } = self.probe_activities(std::slice::from_ref(worktree));
    match process_scan_failure {
      | Some(error) => Err(error),
      | None => Ok(activities.pop().unwrap_or_default()),
    }
  }

  /// `lsof` を 1 回だけ実行して全作業ツリーへ分ける。`lsof` 自体が失敗したら（実行できない・期限切れ・出力が
  /// 壊れている）、または走査が不完全で判別できない作業ツリーがあれば、最初の失敗を別に返す（REV46-016。呼び出し側
  /// が数える）。判別できない作業ツリーは「プロセスなし」とし、見つかったプロセスは保つ。
  fn probe_activities(&mut self, worktrees: &[WorktreePath]) -> ActivityProbe {
    let canonical: Vec<Option<PathBuf>> =
      worktrees.iter().map(|worktree| std::fs::canonicalize(worktree.as_path()).ok()).collect();
    let roots: Vec<&Path> = canonical.iter().flatten().map(PathBuf::as_path).collect();
    let scanned = if roots.is_empty() {
      Ok(Vec::new())
    } else {
      probe_worktree_processes_many(&self.lsof, &self.env, &roots, LSOF_TIMEOUT)
    };
    let (scanned, process_scan_failure) = match scanned {
      | Ok(scanned) => {
        let failure = scanned.iter().find_map(|hit| hit.as_ref().err().cloned());
        (scanned, failure)
      },
      | Err(error) => (Vec::new(), Some(error)),
    };
    let mut hits = scanned.into_iter().map(|hit| hit.unwrap_or(false));
    let activities = canonical
      .iter()
      .map(|canonical| WorktreeActivity { has_worktree_process: canonical.is_some() && hits.next().unwrap_or(false) })
      .collect();
    ActivityProbe { activities, process_scan_failure }
  }
}
