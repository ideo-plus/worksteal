//! `GitWorktreeAdapter` を実 `git` の一時リポジトリで確かめる（#31 の完了条件）。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;
use worksteal_domain::{FencingEpoch, WorktreeState};
use worksteal_runtime::{
  AbsoluteProgram, ChildWorktreeLayout, ChildWorktreePlan, EnvVarName, GitWorktreeAdapter, GitWorktreePort,
  PortErrorKind, RepoId, TaskUlid, WorktreeBase, WorktreeInspection, WorktreePath,
};

const TASK: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

struct Sandbox {
  _dir: TempDir,
  root: PathBuf,
  adapter: GitWorktreeAdapter,
}

impl Sandbox {
  fn new() -> Self {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(dir.path()).expect("canonical tempdir");
    for sub in ["home", "ws", "work", "bin"] {
      fs::create_dir(root.join(sub)).expect("mkdir");
    }
    let sandbox_root = root.clone();
    let run = |dir: &Path, args: &[&str]| git_in(&sandbox_root, dir, args);
    run(&root, &["init", "--bare", "-b", "main", "remote.git"]);
    run(&root, &["init", "-b", "main", "seed"]);
    fs::write(root.join("seed/README.md"), "seed\n").expect("write");
    fs::write(root.join("seed/.gitignore"), "target/\n").expect("write");
    run(&root.join("seed"), &["add", "."]);
    run(&root.join("seed"), &["commit", "-m", "seed"]);
    run(&root.join("seed"), &["push", "../remote.git", "main"]);
    run(&root, &["clone", "remote.git", "clone"]);

    let fake_worksteal = root.join("bin/worksteal");
    let script = format!(
      "#!/bin/sh\nprintf '%s\\n' \"$*\" > '{0}/verify-args'\nexit \"$(cat '{0}/verify-exit')\"\n",
      root.display()
    );
    fs::write(&fake_worksteal, script).expect("fake worksteal");
    fs::set_permissions(&fake_worksteal, fs::Permissions::from_mode(0o755)).expect("chmod");
    fs::write(root.join("verify-exit"), "0").expect("verify exit");

    let path_env = std::env::var_os("PATH").expect("PATH");
    let git = AbsoluteProgram::resolve("git", &path_env).expect("git on PATH");
    let lsof = lsof_program();
    let env = vec![
      (EnvVarName::parse("PATH").expect("name"), path_env.to_string_lossy().into_owned()),
      (EnvVarName::parse("HOME").expect("name"), root.join("home").display().to_string()),
      (EnvVarName::parse("GIT_CONFIG_NOSYSTEM").expect("name"), "1".to_string()),
    ];
    let layout = ChildWorktreeLayout::new(wt(&root.join("clone")), wt(&root.join("ws")), "ws-steal").expect("layout");
    let adapter = GitWorktreeAdapter::new(git, lsof, env, root.join("work"), fake_worksteal)
      .expect("absolute paths")
      .with_repo(RepoId::parse("o/r").expect("repo"), layout);
    Self { _dir: dir, root, adapter }
  }

  fn git(&self, dir: &Path, args: &[&str]) -> String {
    git_in(&self.root, dir, args)
  }

  fn git_output(&self, dir: &Path, args: &[&str]) -> Output {
    git_command(&self.root, dir, args).output().expect("git runs")
  }

  fn child(&mut self, epoch: u64) -> PathBuf {
    let plan = plan(epoch, WorktreeBase::DefaultBranch);
    self.adapter.prepare_child_worktree(&plan).expect("child worktree").as_path().to_path_buf()
  }

  fn inspect(&mut self, path: &Path) -> WorktreeInspection {
    self.adapter.inspect_worktree(&wt(path)).expect("inspection")
  }

  fn state(&mut self, path: &Path) -> WorktreeState {
    self.inspect(path).state
  }

  fn branch(&self, path: &Path) -> String {
    self.git(path, &["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string()
  }

  fn commit(&self, path: &Path, name: &str) {
    fs::write(path.join(name), name).expect("write");
    self.git(path, &["add", name]);
    self.git(path, &["commit", "-m", name]);
  }

  fn remote_ref(&self, branch: &str) -> Option<String> {
    let output = self.git_output(
      &self.root.join("remote.git"),
      &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
    );
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
  }

  fn git_path(&self, path: &Path, name: &str) -> PathBuf {
    PathBuf::from(self.git(path, &["rev-parse", "--path-format=absolute", "--git-path", name]).trim())
  }
}

/// macOS は `/usr/sbin`、CI の Linux は `/usr/bin` に置かれるので、検索パスから引く。
fn lsof_program() -> AbsoluteProgram {
  let mut search = std::env::var_os("PATH").unwrap_or_default();
  search.push(":/usr/sbin:/usr/bin:/sbin");
  AbsoluteProgram::resolve("lsof", &search).expect("lsof is required for the S1(a) checks")
}

fn git_command(root: &Path, dir: &Path, args: &[&str]) -> Command {
  let mut command = Command::new("git");
  command
    .arg("-C")
    .arg(dir)
    .args(args)
    .env("HOME", root.join("home"))
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_AUTHOR_NAME", "t")
    .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
    .env("GIT_COMMITTER_NAME", "t")
    .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
    .stdin(Stdio::null());
  command
}

fn git_in(root: &Path, dir: &Path, args: &[&str]) -> String {
  let output = git_command(root, dir, args).output().expect("git runs");
  assert!(output.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&output.stderr));
  String::from_utf8(output.stdout).expect("utf8")
}

fn wt(path: &Path) -> WorktreePath {
  WorktreePath::parse(path).expect("absolute")
}

fn task() -> TaskUlid {
  TaskUlid::parse(TASK).expect("ulid")
}

fn plan(epoch: u64, base: WorktreeBase) -> ChildWorktreePlan {
  ChildWorktreePlan {
    repo: RepoId::parse("o/r").expect("repo"),
    base,
    task: task(),
    epoch: FencingEpoch::new(epoch).expect("epoch"),
  }
}

/// 相対パスや `~` の `work_dir` では、`core.hooksPath` を Git が作業ツリー基準で解き、防護が黙って効かなくなる（REV31-002）。
#[test]
fn relative_or_tilde_work_dir_and_worksteal_bin_are_rejected() {
  let git = AbsoluteProgram::resolve("git", &std::env::var_os("PATH").expect("PATH")).expect("git on PATH");
  let new = |work_dir: &str, bin: &str| {
    GitWorktreeAdapter::new(git.clone(), lsof_program(), Vec::new(), PathBuf::from(work_dir), PathBuf::from(bin))
  };
  assert!(new("/var/worksteal", "/usr/local/bin/worksteal").is_ok());
  for (work_dir, bin) in [
    ("work", "/usr/local/bin/worksteal"),
    ("~/work", "/usr/local/bin/worksteal"),
    ("./work", "/usr/local/bin/worksteal"),
    ("/var/../work", "/usr/local/bin/worksteal"),
    ("", "/usr/local/bin/worksteal"),
    ("/var/worksteal", "worksteal"),
    ("/var/worksteal", "~/bin/worksteal"),
  ] {
    let error = new(work_dir, bin).expect_err(work_dir);
    assert_eq!(error.kind(), PortErrorKind::Rejected, "{work_dir} {bin}");
  }
}

#[test]
fn prepare_child_worktree_is_idempotent_for_the_same_plan() {
  let mut sandbox = Sandbox::new();
  let first = sandbox.child(1);
  let second = sandbox.child(1);
  assert_eq!(first, second);
  assert_eq!(first, sandbox.root.join("ws/ws-steal-q69g5fav-e1"));
  let listing = sandbox.git(&sandbox.root.join("clone"), &["worktree", "list", "--porcelain"]);
  assert_eq!(listing.matches(&format!("worktree {}\n", first.display())).count(), 1);
  assert_eq!(sandbox.branch(&first), "ws-steal-q69g5fav-e1");
}

#[test]
fn prepare_child_worktree_continues_a_pushed_branch_and_refuses_unknown_refs() {
  let mut sandbox = Sandbox::new();
  let source = sandbox.child(1);
  sandbox.commit(&source, "pushed.txt");
  sandbox.git(&source, &["push", "origin", "HEAD:refs/heads/feature-x"]);
  let continued = plan(2, WorktreeBase::PushedBranch("feature-x".to_string()));
  let child = sandbox.adapter.prepare_child_worktree(&continued).expect("child from pushed branch");
  assert!(child.as_path().join("pushed.txt").is_file());
  for base in [WorktreeBase::PushedBranch("-x".to_string()), WorktreeBase::PushedBranch("a..b".to_string())] {
    assert!(sandbox.adapter.prepare_child_worktree(&plan(3, base)).is_err());
  }
  let missing = plan(4, WorktreeBase::PushedBranch("never-pushed".to_string()));
  assert!(sandbox.adapter.prepare_child_worktree(&missing).is_err());
}

#[test]
fn clean_and_ignored_only_worktrees_are_clean() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrClean);
  fs::create_dir(child.join("target")).expect("mkdir");
  fs::write(child.join("target/out.o"), "bin").expect("write");
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrClean);
}

#[test]
fn pushed_branch_without_local_diff_is_pushed() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  sandbox.commit(&child, "a.txt");
  let branch = sandbox.branch(&child);
  sandbox.git(&child, &["push", "origin", &format!("HEAD:refs/heads/{branch}")]);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithPushedBranch);
}

#[test]
fn each_of_the_six_unpushed_categories_is_unpushed_local_diff() {
  let mut sandbox = Sandbox::new();
  let mut epoch = 0;
  let mut fresh = |sandbox: &mut Sandbox| {
    epoch += 1;
    sandbox.child(epoch)
  };

  let u1 = fresh(&mut sandbox);
  fs::write(u1.join("README.md"), "changed\n").expect("write");
  let u1_staged = fresh(&mut sandbox);
  fs::write(u1_staged.join("README.md"), "staged\n").expect("write");
  sandbox.git(&u1_staged, &["add", "README.md"]);
  let u2 = fresh(&mut sandbox);
  sandbox.commit(&u2, "local.txt");
  let u3 = fresh(&mut sandbox);
  fs::create_dir_all(u3.join("d/e")).expect("mkdir");
  fs::write(u3.join("d/e/f"), "new").expect("write");
  let u4 = fresh(&mut sandbox);
  sandbox.git(&u4, &["checkout", "--detach"]);
  let u5 = fresh(&mut sandbox);
  fs::write(u5.join("README.md"), "stashed\n").expect("write");
  sandbox.git(&u5, &["stash", "push", "-m", "wip"]);
  let u6 = fresh(&mut sandbox);
  sandbox.commit(&u6, "remote-side.txt");
  let branch = sandbox.branch(&u6);
  sandbox.git(&u6, &["push", "origin", &format!("HEAD:refs/heads/{branch}")]);
  sandbox.git(&u6, &["reset", "--hard", "HEAD~1"]);
  sandbox.commit(&u6, "local-side.txt");

  for (name, path) in
    [("U1 unstaged", &u1), ("U1 staged", &u1_staged), ("U2", &u2), ("U3", &u3), ("U4", &u4), ("U5", &u5), ("U6", &u6)]
  {
    assert_eq!(sandbox.state(path), WorktreeState::NoPrWithUnpushedLocalDiff, "{name}");
  }
}

#[test]
fn a_stash_made_in_another_worktree_does_not_change_the_classification() {
  let mut sandbox = Sandbox::new();
  let quiet = sandbox.child(1);
  let busy = sandbox.child(2);
  fs::write(busy.join("README.md"), "other\n").expect("write");
  sandbox.git(&busy, &["stash", "push", "-m", "elsewhere"]);
  let listing = sandbox.git(&quiet, &["stash", "list"]);
  assert!(listing.contains("elsewhere"), "the stash is visible from every worktree");
  assert_eq!(sandbox.state(&quiet), WorktreeState::NoPrClean);
  assert_eq!(sandbox.state(&busy), WorktreeState::NoPrWithUnpushedLocalDiff);
}

#[test]
fn handover_is_safe_only_when_all_four_conditions_hold() {
  let mut sandbox = Sandbox::new();
  let all = sandbox.child(1);
  assert!(sandbox.inspect(&all).unpushed_safe, "S1(a)・S2・S3・S4 all hold");

  let s1 = sandbox.child(2);
  let mut sleeper = Command::new("/bin/sleep").arg("60").current_dir(&s1).spawn().expect("sleep");
  let with_process = sandbox.inspect(&s1).unpushed_safe;
  sleeper.kill().expect("kill");
  sleeper.wait().expect("reap");
  assert!(!with_process, "S1(a): a process with its cwd inside the worktree");

  let s2 = sandbox.child(3);
  fs::write(sandbox.git_path(&s2, "index.lock"), "").expect("lock");
  assert!(!sandbox.inspect(&s2).unpushed_safe, "S2: index.lock");

  let s3 = sandbox.child(4);
  let head = sandbox.git(&s3, &["rev-parse", "HEAD"]);
  fs::write(sandbox.git_path(&s3, "MERGE_HEAD"), head).expect("merge head");
  assert!(!sandbox.inspect(&s3).unpushed_safe, "S3: merge in progress");

  let s4 = sandbox.child(5);
  sandbox.git(&s4, &["checkout", "--detach"]);
  assert!(!sandbox.inspect(&s4).unpushed_safe, "S4: detached HEAD");
}

#[test]
fn paths_outside_the_child_root_are_rejected() {
  let mut sandbox = Sandbox::new();
  let clone = sandbox.root.join("clone");
  assert!(sandbox.adapter.inspect_worktree(&wt(&clone)).is_err());
  let sibling = sandbox.root.join("ws-extra");
  fs::create_dir(&sibling).expect("mkdir");
  assert!(sandbox.adapter.inspect_worktree(&wt(&sibling)).is_err());
}

#[test]
fn push_guard_stays_in_its_worktree_and_gates_every_push() {
  let mut sandbox = Sandbox::new();
  let guarded = sandbox.child(1);
  let other = sandbox.child(2);
  let epoch = FencingEpoch::new(7).expect("epoch");
  sandbox.adapter.install_push_guard(&wt(&guarded), &task(), epoch).expect("guard");
  sandbox.adapter.install_push_guard(&wt(&guarded), &task(), epoch).expect("reinstall is idempotent");

  let guard_dir = sandbox.root.join(format!("work/guards/{TASK}-e7"));
  let hook = guard_dir.join("pre-push");
  assert_eq!(fs::metadata(&hook).expect("hook").permissions().mode() & 0o777, 0o700);
  let configured = sandbox.git(&guarded, &["config", "--worktree", "core.hooksPath"]);
  assert_eq!(Path::new(configured.trim()), guard_dir);
  for unguarded in [&other, &sandbox.root.join("clone")] {
    let output = sandbox.git_output(unguarded, &["config", "core.hooksPath"]);
    assert!(!output.status.success(), "core.hooksPath must not leak to {}", unguarded.display());
  }

  let branch = sandbox.branch(&guarded);
  let target = format!("HEAD:refs/heads/{branch}");
  sandbox.commit(&guarded, "first.txt");
  fs::write(sandbox.root.join("verify-exit"), "3").expect("verify exit");
  let refused = sandbox.git_output(&guarded, &["push", "origin", &target]);
  assert!(!refused.status.success(), "verify-epoch exit 3 stops the push");
  assert_eq!(sandbox.remote_ref(&branch), None);
  let unguarded_push = sandbox.git_output(&other, &["push", "origin", "HEAD:refs/heads/unguarded"]);
  assert!(unguarded_push.status.success(), "the other worktree has no guard");

  fs::write(sandbox.root.join("verify-exit"), "0").expect("verify exit");
  sandbox.git(&guarded, &["push", "origin", &target]);
  let pushed = sandbox.remote_ref(&branch).expect("pushed");
  let args = fs::read_to_string(sandbox.root.join("verify-args")).expect("verify args");
  assert_eq!(args.trim(), format!("verify-epoch --repo o/r --task {TASK} --epoch 7"));

  sandbox.git(&guarded, &["reset", "--hard", "HEAD~1"]);
  sandbox.commit(&guarded, "rewritten.txt");
  let rewrite = sandbox.git_output(&guarded, &["push", "origin", &format!("+{target}")]);
  assert!(!rewrite.status.success());
  assert!(String::from_utf8_lossy(&rewrite.stderr).contains("worksteal: non-fast-forward update is not allowed"));
  assert_eq!(sandbox.remote_ref(&branch).as_deref(), Some(pushed.as_str()));

  let delete = sandbox.git_output(&guarded, &["push", "origin", &format!(":refs/heads/{branch}")]);
  assert!(!delete.status.success());
  assert!(String::from_utf8_lossy(&delete.stderr).contains("worksteal: remote ref deletion is not allowed"));
  assert_eq!(sandbox.remote_ref(&branch).as_deref(), Some(pushed.as_str()));
}
