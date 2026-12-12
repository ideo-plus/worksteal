//! `GitWorktreePort` の実装（検査は読み取りだけ、`fetch` しない、作業ツリー単位の pre-push 防護）。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use worksteal_domain::{FencingEpoch, TimestampSecs, WorktreeState};

use super::super::exited_output::plain_spec;
use super::super::host::probe_worktree_processes;
use super::{
  ChildWorktreeLayout, GitArg, OperationMarkers, RemoteDivergence, UnpushedCategory, WorktreeFacts,
  attributed_stash_count, checked_out_branches, parse_porcelain_v2, render_push_guard,
};
use crate::{
  AbsoluteProgram, BoundedProcessRunner, ChildWorktreePlan, EnvVarName, ExitedOutput, GitWorktreePort, PortError,
  PortErrorKind, RepoId, SocketPath, TaskUlid, WorktreeBase, WorktreeInspection, WorktreePath,
};

const LABEL: &str = "git";
const REMOTE: &str = "origin";
const GIT_TIMEOUT: Duration = Duration::from_secs(30);
const LSOF_TIMEOUT: Duration = Duration::from_secs(10);
const GUARD_MODE: u32 = 0o700;
const HOOK_NAME: &str = "pre-push";

/// `GitWorktreePort` の実装。
///
/// - 対象のパスは、登録したリポジトリの `child_root` の配下（成分単位、symlink を解いた後も）にある作業ツリーの
///   最上位で、Git の共通ディレクトリが登録した主クローンと同じでなければ `Rejected`。
/// - 防護は、既存のフック（`.sample` 以外の実行可能ファイル）や共有設定の `core.worktree`・`core.bare=true` があれば、
///   設定を変える前に `Rejected` で断る（差し替えて黙って無効にしない）。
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
  control_socket: PathBuf,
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
    let control_socket = work_dir.join(SocketPath::FILE_NAME);
    Ok(Self { git, lsof, env, work_dir, worksteal_bin, control_socket, layouts: BTreeMap::new() })
  }

  /// 防護スクリプトが `verify-epoch --socket` に渡す制御ソケット。既定は本番のデーモンの
  /// `<work_dir>/worksteal.sock`（`--dry-run` のデーモンへ問い合わせる試験だけが差し替える）。
  #[must_use]
  pub fn with_control_socket(mut self, socket: &SocketPath) -> Self {
    socket.as_path().clone_into(&mut self.control_socket);
    self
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

  /// 字面の照合に加え、symlink を解いたパスが `child_root` の配下にあり、それが作業ツリーの最上位で、
  /// Git の共通ディレクトリが登録した主クローンと同じことを確かめる（別のチェックアウトを検査・変更しない）。
  fn resolve(&self, target: &WorktreePath) -> Result<(&RepoId, &ChildWorktreeLayout), PortError> {
    let (repo, layout) = self.layout_for(target)?;
    let resolved = canonical(target.as_path())?;
    let root = layout.child_root().as_path();
    let relative = target.as_path().strip_prefix(root).map_err(|_| rejected("invalid child worktree path"))?;
    if resolved != canonical(root)?.join(relative) {
      return Err(rejected("child worktree path redirects to a different checkout"));
    }
    let toplevel = self.git_path(target.as_path(), &GitArg::Toplevel)?;
    let common = self.git_path(target.as_path(), &GitArg::CommonDir)?;
    if toplevel != resolved || common != self.git_path(layout.clone_path().as_path(), &GitArg::CommonDir)? {
      return Err(rejected("worktree is not the root of a checkout of the registered clone"));
    }
    Ok((repo, layout))
  }

  fn git_path(&self, dir: &Path, arg: &GitArg) -> Result<PathBuf, PortError> {
    canonical(Path::new(self.run_text(dir, arg)?.trim_end_matches('\n')))
  }

  fn collect_facts(&self, dir: &Path) -> Result<WorktreeFacts, PortError> {
    let status = parse_porcelain_v2(&self.run_text(dir, &GitArg::Status)?)?;
    let owned_elsewhere = checked_out_branches(&self.run_text(dir, &GitArg::WorktreeList)?);
    let stash_list = self.run_text(dir, &GitArg::StashList)?;
    let attributed_stashes = attributed_stash_count(&stash_list, status.branch.as_deref(), &owned_elsewhere)?;
    let unpushed_commits = self.count(dir, &GitArg::UnpushedCommitCount)?;
    let same_name_remote = match status.branch.as_deref() {
      | Some(branch) => self.same_name_remote(dir, branch)?,
      | None => None,
    };
    Ok(WorktreeFacts { status, unpushed_commits, attributed_stashes, same_name_remote })
  }

  /// 同名のリモート追跡ブランチがあれば、それに対する両方向のコミット数（別の参照に隠されない）。
  fn same_name_remote(&self, dir: &Path, branch: &str) -> Result<Option<RemoteDivergence>, PortError> {
    GitArg::validate_branch_name(branch)?;
    let remote_ref = format!("refs/remotes/{REMOTE}/{branch}");
    if !self.ref_exists(dir, &remote_ref)? {
      return Ok(None);
    }
    let local_only = self.count(dir, &GitArg::LocalOnlyCount(remote_ref.clone()))?;
    let remote_only = self.count(dir, &GitArg::RemoteOnlyCount(remote_ref))?;
    Ok(Some(RemoteDivergence { local_only, remote_only }))
  }

  /// S1(a)：作業ツリー配下を cwd に持つプロセスがないと確かめられたときだけ真。
  fn no_worktree_process(&self, dir: &Path) -> bool {
    let Ok(root) = fs::canonicalize(dir) else { return false };
    matches!(probe_worktree_processes(&self.lsof, &self.env, &root, LSOF_TIMEOUT), Ok(false))
  }

  /// 登録済みで使える作業ツリーなら真。登録だけ残って実体が無い（`prunable`）ものは、ブランチを残したまま
  /// `git worktree prune` で片付ける必要があるので `Rejected`。
  fn is_registered_worktree(&self, clone: &Path, path: &Path) -> Result<bool, PortError> {
    let listing = self.run_text(clone, &GitArg::WorktreeList)?;
    let resolved = fs::canonicalize(path).ok();
    let same = |listed: &Path| {
      listed == path || resolved.as_deref().is_some_and(|c| fs::canonicalize(listed).is_ok_and(|l| l == c))
    };
    let mut entries = listing.split("\n\n");
    let Some(entry) = entries.find(|entry| {
      entry.lines().next().and_then(|line| line.strip_prefix("worktree ")).is_some_and(|listed| same(Path::new(listed)))
    }) else {
      return Ok(false);
    };
    if entry.lines().any(|line| line.starts_with("prunable")) || !path.is_dir() {
      return Err(rejected(
        "child worktree is registered but missing on disk; keep its branch and run `git worktree prune`",
      ));
    }
    Ok(true)
  }

  /// 共有設定に `core.worktree` か `core.bare=true` があると、`extensions.worktreeConfig` を有効にした時点で
  /// 子作業ツリーの解決が変わる。移し替えは運用者に任せ、ここでは断る。
  fn reject_shared_worktree_settings(&self, dir: &Path) -> Result<(), PortError> {
    let core_worktree = self.config_value(dir, &GitArg::SharedCoreWorktree)?;
    let bare = self.config_value(dir, &GitArg::SharedCoreBare)?;
    if core_worktree.is_some() || bare.as_deref() == Some("true") {
      return Err(rejected("shared core.worktree or core.bare=true must be migrated before the push guard"));
    }
    Ok(())
  }

  /// `config --get` の終了コード 1 だけを「未設定」とする。
  fn config_value(&self, dir: &Path, arg: &GitArg) -> Result<Option<String>, PortError> {
    let output = self.run(dir, arg)?;
    match output.code {
      | 0 => output.stdout_text(LABEL).map(|text| Some(text.trim().to_string())),
      | 1 => Ok(None),
      | code => Err(PortError::new(PortErrorKind::Unavailable, &format!("git config --get: exit code {code}"))),
    }
  }

  /// いま Git が使うフックの置き場が worksteal の防護以外で、そこに有効なフックがあれば断る。
  fn reject_foreign_hooks(&self, dir: &Path) -> Result<(), PortError> {
    let hooks = PathBuf::from(self.run_text(dir, &GitArg::HooksDir)?.trim_end_matches('\n'));
    let hooks = fs::canonicalize(&hooks).unwrap_or(hooks);
    let ours = canonical(&self.work_dir.join("guards"))?;
    if hooks.starts_with(&ours) || !has_active_hook(&hooks)? {
      return Ok(());
    }
    Err(rejected("worktree already has active git hooks; the push guard would disable them"))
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
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());
    let staging = dir.join(format!(".{HOOK_NAME}.{}.{nanos}.tmp", std::process::id()));
    let written = write_new_file(&staging, script.as_bytes()).and_then(|()| fs::rename(&staging, &hook));
    if let Err(e) = written {
      fs::remove_file(&staging).ok();
      return Err(io_error("write", e));
    }
    Ok(dir)
  }
}

/// 書き込みごとに専用の名前で排他的に作る（並行する別の書き手と一時ファイルを共有しない）。
fn write_new_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
  let mut file = OpenOptions::new().create_new(true).write(true).mode(GUARD_MODE).open(path)?;
  file.write_all(bytes)?;
  file.sync_all()?;
  fs::set_permissions(path, fs::Permissions::from_mode(GUARD_MODE))
}

/// `.sample` 以外の実行可能な通常ファイルがあれば真。置き場が無ければ偽、読めなければ判別不能。
fn has_active_hook(dir: &Path) -> Result<bool, PortError> {
  let entries = match fs::read_dir(dir) {
    | Ok(entries) => entries,
    | Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
    | Err(e) => {
      return Err(PortError::new(PortErrorKind::Unavailable, &format!("hooks dir: {:?}", e.kind())));
    },
  };
  Ok(entries.filter_map(Result::ok).any(|entry| {
    !entry.file_name().to_string_lossy().ends_with(".sample")
      && fs::metadata(entry.path()).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
  }))
}

fn canonical(path: &Path) -> Result<PathBuf, PortError> {
  fs::canonicalize(path).map_err(|e| {
    PortError::new(PortErrorKind::Unavailable, &format!("git adapter: cannot resolve path ({:?})", e.kind()))
  })
}

fn rejected(why: &str) -> PortError {
  PortError::new(PortErrorKind::Rejected, &format!("git adapter: {why}"))
}

fn now_secs() -> TimestampSecs {
  TimestampSecs::new(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs()))
}

impl GitWorktreePort for GitWorktreeAdapter {
  fn inspect_worktree(&mut self, target: &WorktreePath) -> Result<WorktreeInspection, PortError> {
    self.resolve(target)?;
    let inspected_at = now_secs();
    let dir = target.as_path();
    let facts = self.collect_facts(dir)?;
    let no_process = self.no_worktree_process(dir);
    let markers = OperationMarkers::from_git_paths(&self.run_text(dir, &GitArg::OperationMarkerPaths)?)?;
    let unpushed_safe = no_process && !markers.index_lock && !markers.in_progress && !facts.status.is_detached();
    let state = UnpushedCategory::classify(&facts);
    let pushed_branch = (state == WorktreeState::NoPrWithPushedBranch).then_some(facts.status.branch).flatten();
    Ok(WorktreeInspection { state, unpushed_safe, inspected_at, pushed_branch })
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
      let track = start.starts_with("refs/remotes/");
      GitArg::WorktreeAddNewBranch { path: path.as_path().to_path_buf(), branch, start, track }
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
    let (repo, _) = self.resolve(worktree)?;
    let script = render_push_guard(&self.worksteal_bin, &self.control_socket, repo, task, epoch)?;
    let dir = worktree.as_path();
    self.reject_shared_worktree_settings(dir)?;
    let guard_dir = self.write_guard(task, epoch, &script)?;
    self.reject_foreign_hooks(dir)?;
    self.run(dir, &GitArg::EnableWorktreeConfig)?.require_success("git config extensions.worktreeConfig")?;
    self.run(dir, &GitArg::SetWorktreeHooksPath(guard_dir))?.require_success("git config --worktree core.hooksPath")?;
    Ok(())
  }
}
