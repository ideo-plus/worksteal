//! `HostBudgetPort` の実装（`sysctl`・`heavy-queue` の札と `status`・`lsof`）。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::exited_output::plain_spec;
use super::{HeavyQueueTicket, parse_kern_num_files, parse_status_text, probe_worktree_processes_many};
use crate::{
  AbsoluteProgram, ActivityProbe, BoundedProcessRunner, EnvVarName, ExitedOutput, HostBudgetPort, HostBudgetSample,
  PortError, WorktreeActivity, WorktreePath,
};

const SYSCTL_TIMEOUT: Duration = Duration::from_secs(5);
const LSOF_TIMEOUT: Duration = Duration::from_secs(10);
const SYSCTL_STDOUT_LIMIT: usize = 256;

/// `heavy-queue` の参照先。
#[derive(Debug, Clone)]
struct HeavyQueueSource {
  program: AbsoluteProgram,
  queue_dir: PathBuf,
  status_timeout: Duration,
}

/// ホスト資源と作業ツリーの活動を読む `HostBudgetPort` の実装。
///
/// 取得に失敗したとき `sample_budget` は `Err` を返し、上限値への置き換えは核が行う（アダプタは値を作らない）。
/// `probe_activities` は `lsof` の失敗をプロセスなしに倒して別に返し、heavy-queue の札の有無は保つ。
#[derive(Debug, Clone)]
pub struct HostBudgetMonitor {
  sysctl: AbsoluteProgram,
  lsof: AbsoluteProgram,
  env: Vec<(EnvVarName, String)>,
  heavy_queue: Option<HeavyQueueSource>,
}

impl HostBudgetMonitor {
  /// macOS の `sysctl` の絶対パス。
  pub const SYSCTL_PATH: &str = "/usr/sbin/sysctl";
  /// macOS の `lsof` の絶対パス。
  pub const LSOF_PATH: &str = "/usr/sbin/lsof";

  /// `heavy-queue` を参照しない（実行中の数を 0 とする）監視を作る。`env` は子プロセスへ渡す許可リスト。
  pub const fn new(sysctl: AbsoluteProgram, lsof: AbsoluteProgram, env: Vec<(EnvVarName, String)>) -> Self {
    Self { sysctl, lsof, env, heavy_queue: None }
  }

  /// `heavy-queue` の札を `queue_dir` から読み、読めなければ `program status` の文へ落とす。
  #[must_use]
  pub fn with_heavy_queue(mut self, program: AbsoluteProgram, queue_dir: PathBuf, status_timeout: Duration) -> Self {
    self.heavy_queue = Some(HeavyQueueSource { program, queue_dir, status_timeout });
    self
  }

  /// 札の置き場を `HEAVY_QUEUE_DIR` → `FRAKTOR_CHECK_PR_QUEUE_DIR` → `<home>/.cache/fraktor-rs/check-pr-queue` の順に決める。
  pub fn default_queue_dir(heavy_queue_dir: Option<&str>, fraktor_dir: Option<&str>, home: &Path) -> PathBuf {
    non_empty(heavy_queue_dir)
      .or(non_empty(fraktor_dir))
      .map_or_else(|| home.join(".cache/fraktor-rs/check-pr-queue"), PathBuf::from)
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

  fn running_heavy_jobs(&self, source: &HeavyQueueSource) -> Result<(u16, u16), PortError> {
    if let Ok(tickets) = HeavyQueueTicket::scan(&source.queue_dir) {
      return Ok(HeavyQueueTicket::running_counts(&tickets));
    }
    let args = vec![OsString::from("status")];
    let spec = plain_spec(&source.program, args, &self.env, source.status_timeout, None);
    let output = ExitedOutput::from_outcome(BoundedProcessRunner::run(&spec), "heavy-queue status")?
      .require_success("heavy-queue status")?;
    parse_status_text(output.stdout_text("heavy-queue status")?)
  }

  fn has_heavy_queue_job(&self, worktree: &Path, canonical: Option<&Path>) -> bool {
    let Some(source) = &self.heavy_queue else { return false };
    let Ok(tickets) = HeavyQueueTicket::scan(&source.queue_dir) else { return false };
    tickets
      .iter()
      .filter_map(|t| t.worktree.as_deref())
      .any(|dir| dir.starts_with(worktree) || canonical.is_some_and(|root| dir.starts_with(root)))
  }
}

fn non_empty(dir: Option<&str>) -> Option<&str> {
  dir.filter(|dir| !dir.is_empty())
}

impl HostBudgetPort for HostBudgetMonitor {
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError> {
    let kern_num_files_ratio = self.sample_kern_num_files()?;
    let (active_lean_builds, active_apalache_runs) = match &self.heavy_queue {
      | Some(source) => self.running_heavy_jobs(source)?,
      | None => (0, 0),
    };
    Ok(HostBudgetSample { kern_num_files_ratio, active_lean_builds, active_apalache_runs })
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
  /// が数える）。判別できない作業ツリーは「プロセスなし」とし、見つかったプロセスと heavy-queue の札は保つ。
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
    let activities = worktrees
      .iter()
      .zip(&canonical)
      .map(|(worktree, canonical)| WorktreeActivity {
        has_worktree_process: canonical.is_some() && hits.next().unwrap_or(false),
        has_heavy_queue_job: self.has_heavy_queue_job(worktree.as_path(), canonical.as_deref()),
      })
      .collect();
    ActivityProbe { activities, process_scan_failure }
  }
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use super::HostBudgetMonitor;

  #[test]
  fn queue_dir_prefers_heavy_queue_then_fraktor_then_home_cache() {
    let home = Path::new("/h");
    assert_eq!(HostBudgetMonitor::default_queue_dir(Some("/q1"), Some("/q2"), home), Path::new("/q1"));
    assert_eq!(HostBudgetMonitor::default_queue_dir(None, Some("/q2"), home), Path::new("/q2"));
    assert_eq!(HostBudgetMonitor::default_queue_dir(Some(""), Some("/q2"), home), Path::new("/q2"));
    assert_eq!(
      HostBudgetMonitor::default_queue_dir(None, None, home),
      Path::new("/h/.cache/fraktor-rs/check-pr-queue")
    );
  }
}
