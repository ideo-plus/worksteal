//! 旧 Run の新規作業ツリー計画を、現在の接頭辞に依存せずに実クローンで照合する。

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::time::Duration;

use super::ChildWorktreeLayout;
use crate::adapters::exited_output::plain_spec;
use crate::{
  AbsoluteProgram, BoundedProcessRunner, ChildWorktreePlan, EnvVarName, ExitedOutput, PortError, PortErrorKind,
  WorktreePath,
};

impl ChildWorktreeLayout {
  /// 旧世代のブランチ、Git の登録、ディスクを照合する。不一致や複数候補は運用者に返す。
  pub fn reconcile_child(
    &self,
    plan: &ChildWorktreePlan,
    git: &AbsoluteProgram,
    env: &[(EnvVarName, String)],
  ) -> Result<Option<WorktreePath>, PortError> {
    let suffix = Self::task_suffix(&plan.task, plan.epoch);
    let query = |words: &[&str]| {
      let mut args = vec![
        OsString::from("--no-optional-locks"),
        OsString::from("-C"),
        self.clone_path().as_path().as_os_str().to_owned(),
      ];
      args.extend(words.iter().map(OsString::from));
      let spec = plain_spec(git, args, env, Duration::from_secs(30), None);
      let out = ExitedOutput::from_outcome(BoundedProcessRunner::run(&spec), "git")?.require_success("git")?;
      out.stdout_text("git").map(str::to_owned)
    };
    let branches = query(&["for-each-ref", "--format=%(refname)", &format!("refs/heads/*{suffix}")])?;
    let listing = query(&["worktree", "list", "--porcelain", "-z"])?;
    let registered = registered_trees(&listing, &suffix)?;
    let directories = matching_directories(self.child_root().as_path(), &suffix)?;
    match (registered.as_slice(), directories.as_slice()) {
      | ([], []) if branches.is_empty() => Ok(None),
      | ([record], [path])
        if branches.lines().count() <= 1
          && fs::canonicalize(record).is_ok_and(|r| fs::canonicalize(path).is_ok_and(|p| p == r)) =>
      {
        WorktreePath::parse(path).map(Some).map_err(|_| uncertain())
      },
      | _ => Err(uncertain()),
    }
  }
}

fn uncertain() -> PortError {
  PortError::new(PortErrorKind::Unavailable, "old worktree registration, branch and directory do not agree")
}

fn registered_trees<'a>(listing: &'a str, suffix: &str) -> Result<Vec<&'a Path>, PortError> {
  let mut registered = Vec::new();
  for record in listing
    .strip_suffix("\0\0")
    .filter(|s| !s.is_empty())
    .ok_or_else(uncertain)?
    .split("\0\0")
    .filter(|record| !record.is_empty())
  {
    let mut fields = record.split('\0');
    let path = Path::new(fields.next().and_then(|s| s.strip_prefix("worktree ")).ok_or_else(uncertain)?);
    let matching_branch = fields.any(|s| s.strip_prefix("branch refs/heads/").is_some_and(|b| b.ends_with(suffix)));
    if matching_branch || path.file_name().and_then(|s| s.to_str()).is_some_and(|s| s.ends_with(suffix)) {
      registered.push(path);
    }
  }
  Ok(registered)
}

fn matching_directories(root: &Path, suffix: &str) -> Result<Vec<std::path::PathBuf>, PortError> {
  let mut directories = Vec::new();
  match fs::read_dir(root) {
    | Ok(entries) => {
      for entry in entries {
        let entry = entry.map_err(|_| uncertain())?;
        if entry.file_name().to_str().ok_or_else(uncertain)?.ends_with(suffix) {
          if !entry.file_type().map_err(|_| uncertain())?.is_dir() {
            return Err(uncertain());
          }
          directories.push(entry.path());
        }
      }
    },
    | Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
    | Err(_) => return Err(uncertain()),
  }
  Ok(directories)
}
