//! `GitWorktreePort` の実装（検査は読み取りだけ、`fetch` しない、作業ツリー単位の pre-push 防護）。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use worksteal_domain::{FencingEpoch, TimestampSecs};

use super::super::exited_output::plain_spec;
use super::super::host::probe_worktree_processes;
use super::{
  ChildWorktreeLayout, GitArg, OperationMarkers, UnpushedCategory, WorktreeFacts, attributed_stash_count,
  parse_porcelain_v2, render_push_guard,
};
use crate::{
  AbsoluteProgram, BoundedProcessRunner, ChildWorktreePlan, EnvVarName, ExitedOutput, GitWorktreePort, PortError,
  PortErrorKind, RepoId, TaskUlid, WorktreeBase, WorktreeInspection, WorktreePath,
};

const LABEL: &str = "git";
const REMOTE: &str = "origin";
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const LSOF_TIMEOUT: Duration = Duration::from_secs(10);
const GUARD_MODE: u32 = 0o700;
const HOOK_NAME: &str = "pre-push";

/// `GitWorktreePort` の実装。
///
/// - 対象のパスは、登録したリポジトリの `child_root` の配下（成分単位）でなければ `Rejected`。
/// - 検査は `GIT_OPTIONAL_LOCKS=0` と `--no-optional-locks` で `index.lock` を取らず、`fetch` もしない。
/// - `unpushed_safe` は S1(a)（作業ツリー配下を cwd に持つプロセスがない）・S2（`index.lock` がない）・
///   S3（進行中の操作がない）・S4（detached HEAD でない）の論理積。プロセスを確かめられなければ偽にする。
///   旧ワーカーの終了（S1(b)）は核が合成する。
#[derive(Debug, Clone)]
pub struct GitWorktreeAdapter {
  git: AbsoluteProgram,
  lsof: AbsoluteProgram,
  env: Vec<(EnvVarName, String)>,
  work_dir: PathBuf,
  worksteal_bin: PathBuf,
  layouts: BTreeMap<RepoId, ChildWorktreeLayout>,
}

impl GitWorktreeAdapter {
  /// アダプタを作る。`env` は子プロセスへ渡す許可リストで、`GIT_OPTIONAL_LOCKS=0` を足す。
  /// 防護スクリプトは `<work_dir>/guards/` に置き、`worksteal_bin verify-epoch` を呼ぶ。
  /// `work_dir` と `worksteal_bin` は `..` と NUL を含まない絶対パスでなければ `Rejected`。相対パスや `~` だと、
  /// Git は `core.hooksPath` を作業ツリー基準で解き、防護が黙って効かなくなるため。
  pub fn new(
    git: AbsoluteProgram,
    lsof: AbsoluteProgram,
    mut env: Vec<(EnvVarName, String)>,
    work_dir: PathBuf,
    worksteal_bin: PathBuf,
  ) -> Result<Self, PortError> {
    for (name, path) in [("work_dir", &work_dir), ("worksteal_bin", &worksteal_bin)] {
      if WorktreePath::parse(path).is_err() {
        return Err(PortError::new(PortErrorKind::Rejected, &format!("git adapter: {name} must be an absolute path")));
      }
    }
    env.retain(|(name, _)| name.as_str() != "GIT_OPTIONAL_LOCKS");
    env.extend(EnvVarName::parse("GIT_OPTIONAL_LOCKS").map(|name| (name, "0".to_string())));
    Ok(Self { git, lsof, env, work_dir, worksteal_bin, layouts: BTreeMap::new() })
  }

  /// リポジトリの子作業ツリーの置き場を登録する。
  #[must_use]
  pub fn with_repo(mut self, repo: RepoId, layout: ChildWorktreeLayout) -> Self {
    self.layouts.insert(repo, layout);
    self
  }

  fn run(&self, dir: &Path, arg: &GitArg) -> Result<ExitedOutput, PortError> {
    let mut args = vec![OsString::from("--no-optional-locks"), OsString::from("-C"), dir.as_os_str().to_os_string()];
    args.extend(arg.argv());
    let spec = plain_spec(&self.git, args, &self.env, GIT_TIMEOUT, None);
    let output = ExitedOutput::from_outcome(BoundedProcessRunner::run(&spec), LABEL)?;
    if output.truncated {
      return Err(PortError::new(PortErrorKind::Malformed, "git: output exceeded the limit"));
    }
    Ok(output)
  }

  fn run_text(&self, dir: &Path, arg: &GitArg) -> Result<String, PortError> {
    let output = self.run(dir, arg)?.require_success(LABEL)?;
    output.stdout_text(LABEL).map(str::to_string)
  }

  /// 参照があるか。`rev-parse --verify --quiet` の終了コード 1 だけを「ない」とする。
  fn ref_exists(&self, dir: &Path, name: &str) -> Result<bool, PortError> {
    match self.run(dir, &GitArg::VerifyRef(name.to_string()))?.code {
      | 0 => Ok(true),
      | 1 => Ok(false),
      | code => Err(PortError::new(PortErrorKind::Unavailable, &format!("git rev-parse --verify: exit code {code}"))),
    }
  }

  fn count(&self, dir: &Path, arg: &GitArg) -> Result<u64, PortError> {
    self
      .run_text(dir, arg)?
      .trim()
      .parse()
      .map_err(|_| PortError::new(PortErrorKind::Malformed, "git: count is not a number"))
  }

  fn layout_for(&self, worktree: &WorktreePath) -> Result<(&RepoId, &ChildWorktreeLayout), PortError> {
    let mut matches = self.layouts.iter().filter(|(_, layout)| worktree.within(layout.child_root().as_path()));
    match (matches.next(), matches.next()) {
      | (Some(found), None) => Ok(found),
      | (None, _) => Err(PortError::new(PortErrorKind::Rejected, "worktree is outside every configured child root")),
      | (Some(_), Some(_)) => Err(PortError::new(PortErrorKind::Rejected, "worktree matches more than one repository")),
    }
  }

  fn collect_facts(&self, dir: &Path) -> Result<WorktreeFacts, PortError> {
    let status = parse_porcelain_v2(&self.run_text(dir, &GitArg::Status)?)?;
    let attributed_stashes =
      attributed_stash_count(&self.run_text(dir, &GitArg::StashList)?, status.branch.as_deref())?;
    let unpushed_commits = self.count(dir, &GitArg::UnpushedCommitCount)?;
    let remote_only_commits = match status.branch.as_deref() {
      | Some(branch) => {
        GitArg::validate_branch_name(branch)?;
        let remote_ref = format!("refs/remotes/{REMOTE}/{branch}");
        if self.ref_exists(dir, &remote_ref)? {
          Some(self.count(dir, &GitArg::RemoteOnlyCount(remote_ref))?)
        } else {
          None
        }
      },
      | None => None,
    };
    Ok(WorktreeFacts { status, unpushed_commits, attributed_stashes, remote_only_commits })
  }

  /// S1(a)：作業ツリー配下を cwd に持つプロセスがないと確かめられたときだけ真。
  fn no_worktree_process(&self, dir: &Path) -> bool {
    let Ok(root) = fs::canonicalize(dir) else { return false };
    matches!(probe_worktree_processes(&self.lsof, &self.env, &root, LSOF_TIMEOUT), Ok(false))
  }

  fn is_registered_worktree(&self, clone: &Path, path: &Path) -> Result<bool, PortError> {
    let listing = self.run_text(clone, &GitArg::WorktreeList)?;
    let canonical = fs::canonicalize(path).ok();
    Ok(listing.lines().filter_map(|line| line.strip_prefix("worktree ")).map(Path::new).any(|listed| {
      listed == path || canonical.as_deref().is_some_and(|c| fs::canonicalize(listed).is_ok_and(|l| l == c))
    }))
  }

  fn start_ref(base: &WorktreeBase) -> Result<String, PortError> {
    match base {
      | WorktreeBase::DefaultBranch => Ok(format!("refs/remotes/{REMOTE}/HEAD")),
      | WorktreeBase::PushedBranch(branch) => {
        GitArg::validate_branch_name(branch)?;
        Ok(format!("refs/remotes/{REMOTE}/{branch}"))
      },
      | WorktreeBase::Pr(number) => Ok(format!("refs/pull/{}/head", number.get())),
    }
  }

  fn write_guard(&self, task: &TaskUlid, epoch: FencingEpoch, script: &str) -> Result<PathBuf, PortError> {
    let io_error = |what: &str, e: std::io::Error| {
      PortError::new(PortErrorKind::Unavailable, &format!("push guard: {what} ({:?})", e.kind()))
    };
    let dir = self.work_dir.join("guards").join(format!("{}-e{}", task.as_str(), epoch.get()));
    fs::create_dir_all(&dir).map_err(|e| io_error("create dir", e))?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(GUARD_MODE)).map_err(|e| io_error("chmod dir", e))?;
    let hook = dir.join(HOOK_NAME);
    if fs::read(&hook).is_ok_and(|current| current == script.as_bytes()) {
      fs::set_permissions(&hook, fs::Permissions::from_mode(GUARD_MODE)).map_err(|e| io_error("chmod", e))?;
      return Ok(dir);
    }
    let staging = dir.join(format!(".{HOOK_NAME}.tmp"));
    let mut file = OpenOptions::new()
      .create(true)
      .truncate(true)
      .write(true)
      .mode(GUARD_MODE)
      .open(&staging)
      .map_err(|e| io_error("open", e))?;
    file.write_all(script.as_bytes()).and_then(|()| file.sync_all()).map_err(|e| io_error("write", e))?;
    fs::set_permissions(&staging, fs::Permissions::from_mode(GUARD_MODE)).map_err(|e| io_error("chmod", e))?;
    fs::rename(&staging, &hook).map_err(|e| io_error("rename", e))?;
    Ok(dir)
  }
}

fn now_secs() -> TimestampSecs {
  TimestampSecs::new(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs()))
}

impl GitWorktreePort for GitWorktreeAdapter {
  fn inspect_worktree(&mut self, target: &WorktreePath) -> Result<WorktreeInspection, PortError> {
    self.layout_for(target)?;
    let dir = target.as_path();
    let facts = self.collect_facts(dir)?;
    let markers = OperationMarkers::from_git_paths(&self.run_text(dir, &GitArg::OperationMarkerPaths)?)?;
    let unpushed_safe =
      !markers.index_lock && !markers.in_progress && !facts.status.is_detached() && self.no_worktree_process(dir);
    Ok(WorktreeInspection { state: UnpushedCategory::classify(&facts), unpushed_safe, inspected_at: now_secs() })
  }

  fn prepare_child_worktree(&mut self, plan: &ChildWorktreePlan) -> Result<WorktreePath, PortError> {
    let Some(layout) = self.layouts.get(&plan.repo) else {
      return Err(PortError::new(PortErrorKind::Rejected, "repository has no child worktree layout"));
    };
    let path = layout.child_path(&plan.task, plan.epoch)?;
    let branch = layout.child_name(&plan.task, plan.epoch);
    let clone = layout.clone_path().as_path();
    if self.is_registered_worktree(clone, path.as_path())? {
      return Ok(path);
    }
    if fs::symlink_metadata(path.as_path()).is_ok() {
      return Err(PortError::new(
        PortErrorKind::Rejected,
        "child worktree path exists but is not a registered worktree",
      ));
    }
    let arg = if self.ref_exists(clone, &format!("refs/heads/{branch}"))? {
      GitArg::WorktreeAddExistingBranch { path: path.as_path().to_path_buf(), branch }
    } else {
      let start = Self::start_ref(&plan.base)?;
      if !self.ref_exists(clone, &start)? {
        return Err(PortError::new(PortErrorKind::Unavailable, "start ref is not available locally (no fetch)"));
      }
      GitArg::WorktreeAddNewBranch { path: path.as_path().to_path_buf(), branch, start }
    };
    self.run(clone, &arg)?.require_success("git worktree add")?;
    Ok(path)
  }

  fn install_push_guard(
    &mut self,
    worktree: &WorktreePath,
    task: &TaskUlid,
    epoch: FencingEpoch,
  ) -> Result<(), PortError> {
    let (repo, _) = self.layout_for(worktree)?;
    let script = render_push_guard(&self.worksteal_bin, repo, task, epoch)?;
    let guard_dir = self.write_guard(task, epoch, &script)?;
    let dir = worktree.as_path();
    self.run(dir, &GitArg::EnableWorktreeConfig)?.require_success("git config extensions.worktreeConfig")?;
    self.run(dir, &GitArg::SetWorktreeHooksPath(guard_dir))?.require_success("git config --worktree core.hooksPath")?;
    Ok(())
  }
}
