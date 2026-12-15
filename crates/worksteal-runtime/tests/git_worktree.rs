//! `GitWorktreeAdapter` を実 `git` の一時リポジトリで確かめる（#31 の完了条件）。

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Instant;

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
    let lsof = mock_lsof(&root);

    let path_env = std::env::var_os("PATH").expect("PATH");
    let git = AbsoluteProgram::resolve("git", &path_env).expect("git on PATH");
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

  /// モックの `lsof` に、cwd が `path` の配下にあるプロセスを 1 つ報告させる。
  fn hold_cwd(&self, path: &Path) {
    let cwd = fs::canonicalize(path).expect("canonical cwd");
    fs::write(self.root.join(MOCK_LSOF_CWDS), format!("p1\nfcwd\nn{}\n", cwd.display())).expect("mock lsof cwd");
  }

  /// `unpushed_safe` を確かめ、外れたら S1(a) を決めたモックの `lsof` の様子と検査の所要時間を添える。
  #[track_caller]
  fn assert_unpushed_safe(&mut self, path: &Path, expected: bool, condition: &str) {
    let started = Instant::now();
    let actual = self.inspect(path).unpushed_safe;
    let elapsed = started.elapsed();
    assert_eq!(actual, expected, "{condition}: unpushed_safe; {}; inspection took {elapsed:?}", self.lsof_report());
  }

  fn lsof_report(&self) -> String {
    let log = fs::read_to_string(self.root.join(MOCK_LSOF_LOG)).unwrap_or_default();
    let count = |event: &str| log.lines().filter(|line| *line == event).count();
    let (started, finished) = (count("start"), count("finish"));
    let verdict = if started > finished {
      "a mock lsof run failed or hit the adapter's lsof deadline, so S1(a) fell to the safe-side false"
    } else {
      "every mock lsof run finished"
    };
    format!("{verdict} (mock lsof started {started} / finished {finished})")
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

const MOCK_LSOF_CWDS: &str = "mock-lsof-cwds";
const MOCK_LSOF_LOG: &str = "mock-lsof-log";

/// S1(a) の判定に使うモックの `lsof`。実 `lsof` はホスト全体を走査し、負荷時に期限（10 秒）を超えて
/// S1(a) が安全側の偽に倒れる（#96）。`hold_cwd` で書いた `-F pn` 形式の行だけを返す。
/// 実 `lsof` と実プロセスでの照合は `host_budget.rs` が確かめる。
fn mock_lsof(root: &Path) -> AbsoluteProgram {
  let path = root.join("bin/lsof");
  fs::write(root.join(MOCK_LSOF_CWDS), "").expect("mock lsof cwds");
  let script = format!(
    "#!/bin/sh\necho start >> '{0}/{MOCK_LSOF_LOG}'\ncat '{0}/{MOCK_LSOF_CWDS}' || exit 2\necho finish >> '{0}/{MOCK_LSOF_LOG}'\n",
    root.display()
  );
  fs::write(&path, script).expect("mock lsof");
  fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
  AbsoluteProgram::new(&path).expect("absolute")
}

fn git_command(root: &Path, dir: &Path, args: &[&str]) -> Command {
  let mut command = Command::new("git");
  command
    .arg("-C")
    .arg(dir)
    .args(args)
    .env_clear()
    .env("PATH", std::env::var_os("PATH").expect("PATH"))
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
  let lsof = AbsoluteProgram::new(Path::new("/nonexistent/lsof")).expect("absolute");
  let new = |work_dir: &str, bin: &str| {
    GitWorktreeAdapter::new(git.clone(), lsof.clone(), Vec::new(), PathBuf::from(work_dir), PathBuf::from(bin))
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
  let inspection = sandbox.inspect(&child);
  assert_eq!(inspection.state, WorktreeState::NoPrWithPushedBranch);
  assert_eq!(inspection.pushed_branch, Some(branch), "the continuation base is the inspected branch");
}

/// push 済みブランチ以外の状態では、続行の起点になるブランチ名を返さない。
#[test]
fn only_a_pushed_branch_carries_its_name() {
  let mut sandbox = Sandbox::new();
  let clean = sandbox.child(1);
  let unpushed = sandbox.child(2);
  sandbox.commit(&unpushed, "local.txt");
  for (path, state) in [(&clean, WorktreeState::NoPrClean), (&unpushed, WorktreeState::NoPrWithUnpushedLocalDiff)] {
    let inspection = sandbox.inspect(path);
    assert_eq!(inspection.state, state);
    assert_eq!(inspection.pushed_branch, None, "{state:?}");
  }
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
  sandbox.assert_unpushed_safe(&all, true, "S1(a)・S2・S3・S4 all hold");

  let s2 = sandbox.child(3);
  fs::write(sandbox.git_path(&s2, "index.lock"), "").expect("lock");
  sandbox.assert_unpushed_safe(&s2, false, "S2: index.lock");

  let s3 = sandbox.child(4);
  let head = sandbox.git(&s3, &["rev-parse", "HEAD"]);
  fs::write(sandbox.git_path(&s3, "MERGE_HEAD"), head).expect("merge head");
  sandbox.assert_unpushed_safe(&s3, false, "S3: merge in progress");

  let s4 = sandbox.child(5);
  sandbox.git(&s4, &["checkout", "--detach"]);
  sandbox.assert_unpushed_safe(&s4, false, "S4: detached HEAD");

  let s1 = sandbox.child(2);
  sandbox.hold_cwd(&s1);
  sandbox.assert_unpushed_safe(&s1, false, "S1(a): a process with its cwd inside the worktree");
  sandbox.assert_unpushed_safe(&all, true, "S1(a): a process in another worktree does not count");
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
  let socket = sandbox.root.join("work").join("worksteal.sock");
  assert_eq!(args.trim(), format!("verify-epoch --socket {} --repo o/r --task {TASK} --epoch 7", socket.display()));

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

const SHA256_NULL: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn run_hook(sandbox: &Sandbox, worktree: &Path, line: &str) -> Output {
  use std::io::Write as _;
  let hook = sandbox.root.join(format!("work/guards/{TASK}-e7/pre-push"));
  let mut child = Command::new("/bin/sh")
    .arg(&hook)
    .args(["origin", "remote.git"])
    .current_dir(worktree)
    .env_clear()
    .env("PATH", std::env::var_os("PATH").expect("PATH"))
    .env("HOME", sandbox.root.join("home"))
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("hook runs");
  child.stdin.take().expect("stdin").write_all(format!("{line}\n").as_bytes()).expect("write stdin");
  child.wait_with_output().expect("hook exits")
}

/// SHA-256 のリポジトリでは null の OID が 64 桁になる。新しい参照の初回 push を止めてはならない。
#[test]
fn null_object_ids_of_either_hash_length_are_recognised() {
  let mut sandbox = Sandbox::new();
  let guarded = sandbox.child(1);
  sandbox.adapter.install_push_guard(&wt(&guarded), &task(), FencingEpoch::new(7).expect("epoch")).expect("guard");
  let head = sandbox.git(&guarded, &["rev-parse", "HEAD"]).trim().to_string();
  let created = run_hook(&sandbox, &guarded, &format!("refs/heads/b {head} refs/heads/b {SHA256_NULL}"));
  assert!(created.status.success(), "{}", String::from_utf8_lossy(&created.stderr));
  let deleted = run_hook(&sandbox, &guarded, &format!("(delete) {SHA256_NULL} refs/heads/b {head}"));
  assert!(!deleted.status.success());
  assert!(String::from_utf8_lossy(&deleted.stderr).contains("worksteal: remote ref deletion is not allowed"));
}

/// 子作業ツリーの置き場の配下でも、symlink で別のチェックアウトへ解決されるパスや作業ツリーの途中のパスは拒否する。
#[test]
fn paths_resolving_to_another_checkout_or_below_the_root_are_rejected() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let link = sandbox.root.join("ws/elsewhere");
  std::os::unix::fs::symlink(sandbox.root.join("seed"), &link).expect("symlink");
  let epoch = FencingEpoch::new(7).expect("epoch");
  assert_eq!(sandbox.adapter.inspect_worktree(&wt(&link)).expect_err("symlink").kind(), PortErrorKind::Rejected);
  assert!(sandbox.adapter.install_push_guard(&wt(&link), &task(), epoch).is_err());
  assert!(!sandbox.git_output(&sandbox.root.join("seed"), &["config", "core.hooksPath"]).status.success());
  fs::create_dir(child.join("sub")).expect("mkdir");
  assert_eq!(
    sandbox.adapter.inspect_worktree(&wt(&child.join("sub"))).expect_err("nested").kind(),
    PortErrorKind::Rejected
  );
}

/// 手で消した作業ツリーは `prunable` として一覧に残る。存在しないパスを成功として返さない。
#[test]
fn a_registered_worktree_missing_on_disk_is_not_reused() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  fs::remove_dir_all(&child).expect("remove");
  let error = sandbox.adapter.prepare_child_worktree(&plan(1, WorktreeBase::DefaultBranch)).expect_err("missing");
  assert_eq!(error.kind(), PortErrorKind::Rejected);
  assert!(sandbox.git(&sandbox.root.join("clone"), &["branch", "--list", "ws-steal-q69g5fav-e1"]).contains("e1"));
}

/// 書き込みごとに専用の一時ファイルを使うので、残った一時ファイルの名前に左右されない。
#[test]
fn a_leftover_staging_entry_does_not_block_the_guard() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let guard_dir = sandbox.root.join(format!("work/guards/{TASK}-e7"));
  fs::create_dir_all(guard_dir.join(".pre-push.tmp")).expect("leftover");
  sandbox.adapter.install_push_guard(&wt(&child), &task(), FencingEpoch::new(7).expect("epoch")).expect("guard");
  assert!(guard_dir.join("pre-push").is_file());
}

/// 共有設定の `core.worktree` は、`extensions.worktreeConfig` を有効にすると子作業ツリーの解決を壊す。
#[test]
fn a_shared_core_worktree_blocks_the_guard_before_any_config_change() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let clone = sandbox.root.join("clone");
  sandbox.git(&clone, &["config", "core.worktree", &clone.display().to_string()]);
  let error = sandbox.adapter.install_push_guard(&wt(&child), &task(), FencingEpoch::new(7).expect("epoch"));
  assert_eq!(error.expect_err("shared core.worktree").kind(), PortErrorKind::Rejected);
  assert!(!sandbox.git_output(&clone, &["config", "--local", "extensions.worktreeConfig"]).status.success());
}

/// 既存のフックを差し替えて黙って無効にしない。自分の防護だけならエポックを上げて付け直せる。
#[test]
fn existing_hooks_block_the_guard_but_an_epoch_bump_of_our_own_guard_passes() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let epoch = |n| FencingEpoch::new(n).expect("epoch");
  sandbox.adapter.install_push_guard(&wt(&child), &task(), epoch(7)).expect("guard e7");
  sandbox.adapter.install_push_guard(&wt(&child), &task(), epoch(8)).expect("guard e8");
  let configured = sandbox.git(&child, &["config", "--worktree", "core.hooksPath"]);
  assert_eq!(Path::new(configured.trim()), sandbox.root.join(format!("work/guards/{TASK}-e8")));

  let hooked = sandbox.child(2);
  let hook = sandbox.git_path(&hooked, "hooks").join("pre-push");
  fs::write(&hook, "#!/bin/sh\nexit 0\n").expect("hook");
  fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod");
  let error = sandbox.adapter.install_push_guard(&wt(&hooked), &task(), epoch(7)).expect_err("existing hook");
  assert_eq!(error.kind(), PortErrorKind::Rejected);
  assert!(!sandbox.git_output(&hooked, &["config", "--worktree", "core.hooksPath"]).status.success());
}

/// 別のリモート参照が HEAD を含んでも、同名のリモートブランチとの diverged を見落とさない。
#[test]
fn divergence_from_the_same_name_branch_is_not_masked_by_another_remote_ref() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let branch = sandbox.branch(&child);
  sandbox.commit(&child, "remote-side.txt");
  sandbox.git(&child, &["push", "origin", &format!("HEAD:refs/heads/{branch}")]);
  sandbox.git(&child, &["reset", "--hard", "HEAD~1"]);
  sandbox.commit(&child, "local-side.txt");
  sandbox.git(&child, &["push", "origin", "HEAD:refs/heads/backup"]);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithUnpushedLocalDiff);
}

/// 同名のリモートブランチより先行した HEAD は、別のリモート参照が含んでいても未 push 差分（続行すると最新のコミットを落とす）。
#[test]
fn a_head_ahead_of_the_same_name_branch_is_not_masked_by_another_remote_ref() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let branch = sandbox.branch(&child);
  sandbox.commit(&child, "pushed.txt");
  sandbox.git(&child, &["push", "origin", &format!("HEAD:refs/heads/{branch}")]);
  sandbox.commit(&child, "newest.txt");
  sandbox.git(&child, &["push", "origin", "HEAD:refs/heads/backup"]);
  let inspection = sandbox.inspect(&child);
  assert_eq!(inspection.state, WorktreeState::NoPrWithUnpushedLocalDiff);
  assert_eq!(inspection.pushed_branch, None);
}

/// 同名のリモートブランチが HEAD より先行しているだけなら、HEAD のコミットは失われないので push 済み。
#[test]
fn a_same_name_branch_ahead_of_head_stays_pushed() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let branch = sandbox.branch(&child);
  sandbox.commit(&child, "a.txt");
  sandbox.commit(&child, "b.txt");
  sandbox.git(&child, &["push", "origin", &format!("HEAD:refs/heads/{branch}")]);
  sandbox.git(&child, &["reset", "--hard", "HEAD~1"]);
  let inspection = sandbox.inspect(&child);
  assert_eq!(inspection.state, WorktreeState::NoPrWithPushedBranch);
  assert_eq!(inspection.pushed_branch, Some(branch));
}

/// upstream 未設定は未 push 差分（REQ-WS-023）。同名のリモートブランチがあっても push 済みとしない。
#[test]
fn a_branch_without_an_upstream_is_unpushed_local_diff() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let branch = sandbox.branch(&child);
  sandbox.git(&child, &["push", "origin", &format!("HEAD:refs/heads/{branch}")]);
  sandbox.git(&child, &["branch", "--unset-upstream"]);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithUnpushedLocalDiff);
}

/// ブランチ名を変えても stash の件名は古い名前のまま。持ち主を示せない stash は数える。
#[test]
fn a_stash_survives_a_branch_rename() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  fs::write(child.join("README.md"), "saved\n").expect("write");
  sandbox.git(&child, &["stash", "push", "-m", "saved"]);
  sandbox.git(&child, &["branch", "-m", "renamed"]);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithUnpushedLocalDiff);
}

#[test]
fn utf8_branch_names_are_inspected_and_continued() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  sandbox.git(&child, &["checkout", "-b", "作業"]);
  sandbox.commit(&child, "a.txt");
  sandbox.git(&child, &["push", "origin", "HEAD:refs/heads/作業"]);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithUnpushedLocalDiff, "no upstream");
  let continued = plan(2, WorktreeBase::PushedBranch("作業".to_string()));
  let next = sandbox.adapter.prepare_child_worktree(&continued).expect("child from a UTF-8 branch");
  assert!(next.as_path().join("a.txt").is_file());
}

/// 利用者の設定（`branch.autoSetupMerge=false`）に左右されず、新しい子作業ツリーは起点を upstream に持ち clean になる。
#[test]
fn a_fresh_child_tracks_its_start_regardless_of_user_config() {
  let mut sandbox = Sandbox::new();
  fs::write(sandbox.root.join("home/.gitconfig"), "[branch]\n\tautoSetupMerge = false\n").expect("gitconfig");
  let child = sandbox.child(1);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrClean);
}

/// 別の作業ツリーがチェックアウトしているブランチの stash は、その作業ツリーのものとして子の分類を変えない。
#[test]
fn a_stash_of_a_branch_checked_out_elsewhere_does_not_taint_children() {
  let mut sandbox = Sandbox::new();
  let clone = sandbox.root.join("clone");
  sandbox.git(&clone, &["checkout", "-b", "side"]);
  fs::write(clone.join("README.md"), "side\n").expect("write");
  sandbox.git(&clone, &["stash", "push", "-m", "side-wip"]);
  let child = sandbox.child(1);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrClean);
}

/// どの作業ツリーもチェックアウトしていない休眠ブランチの stash は持ち主を示せないので、子の未 push 差分として数える。
#[test]
fn a_stash_of_a_dormant_branch_is_counted_conservatively() {
  let mut sandbox = Sandbox::new();
  let clone = sandbox.root.join("clone");
  sandbox.git(&clone, &["checkout", "-b", "side"]);
  fs::write(clone.join("README.md"), "side\n").expect("write");
  sandbox.git(&clone, &["stash", "push", "-m", "side-wip"]);
  sandbox.git(&clone, &["checkout", "main"]);
  let child = sandbox.child(1);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithUnpushedLocalDiff);
}

/// stash した後にブランチを改名し、元の名前を作り直しても（チェックアウトしなければ）stash を黙殺しない。
#[test]
fn a_stash_survives_a_rename_and_recreation_of_its_branch_name() {
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  let original = sandbox.branch(&child);
  fs::write(child.join("README.md"), "saved\n").expect("write");
  sandbox.git(&child, &["stash", "push", "-m", "saved"]);
  sandbox.git(&child, &["branch", "-m", "renamed"]);
  sandbox.git(&child, &["branch", &original]);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithUnpushedLocalDiff);
}

#[test]
fn sc_017_018_recheck_before_launch_preserves_unpushed_work() {
  use worksteal_runtime::{
    DeliveryOutcome, FakeGitHub, FakeHostBudget, FakeNotifier, FakeOrca, HostBudgetSample, IdempotencyKey, LaunchOrder,
    ModelName, OutboxPayload, PortBundle, WorkerId, WorkerLaunch, WorktreeAssignment, deliver,
  };
  let mut sandbox = Sandbox::new();
  let child = sandbox.child(1);
  sandbox.commit(&child, "local.txt");
  fs::write(child.join("README.md"), "modified").unwrap();
  fs::write(child.join("untracked"), "unsaved").unwrap();
  let head = sandbox.git(&child, &["rev-parse", "HEAD"]);
  assert_eq!(sandbox.state(&child), WorktreeState::NoPrWithUnpushedLocalDiff);
  sandbox.assert_unpushed_safe(&child, true, "S1(a)・S2・S3・S4 all hold before the lock");
  let lock = sandbox.git_path(&child, "index.lock");
  fs::write(&lock, "held").unwrap();
  let order = LaunchOrder {
    agent: Some("claude".into()),
    launch: WorkerLaunch {
      repo: RepoId::parse("o/r").unwrap(),
      orca_repo_id: "repo-1".into(),
      worker: WorkerId::parse("worker-2").unwrap(),
      task: task(),
      epoch: FencingEpoch::new(2).unwrap(),
      issues: Vec::new(),
      pr: None,
      resume: false,
      model: ModelName::parse("claude-opus").unwrap(),
      worktree: WorktreeAssignment::Existing(wt(&child)),
      idempotency_key: IdempotencyKey::parse(&format!("spawn:o/r:{TASK}:2")).unwrap(),
    },
    record_start: false,
  };
  let payload = OutboxPayload::Launch(order.clone());
  let mut orca = FakeOrca::new();
  let mut github = FakeGitHub::new();
  let mut host = FakeHostBudget::new(HostBudgetSample {
    kern_num_files_ratio: worksteal_domain::Permille::new(100).unwrap(),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  });
  let mut notifier = FakeNotifier::new();
  let mut attempt = |sandbox: &mut Sandbox, orca: &mut FakeOrca| {
    deliver(
      &mut PortBundle {
        github: &mut github,
        git: &mut sandbox.adapter,
        orca,
        host: &mut host,
        notifier: &mut notifier,
      },
      &payload,
    )
  };
  let blocked = attempt(&mut sandbox, &mut orca);
  assert_eq!(orca.distinct_starts(), 0, "{blocked:?}");
  assert!(!sandbox.root.join("work/guards").join(format!("{TASK}-e2")).exists());
  assert_eq!(fs::read_to_string(&lock).unwrap(), "held");
  fs::remove_file(lock).unwrap();
  let DeliveryOutcome::Prepared { worktree, permitted: true } = attempt(&mut sandbox, &mut orca) else {
    panic!("safe existing worktree must be prepared; {}", sandbox.lsof_report())
  };
  assert_eq!(orca.distinct_starts(), 0);
  let result = worksteal_runtime::SyncDriver::new(sandbox.root.join("config.yaml"), crate::support::env()).execute(
    &mut PortBundle {
      github: &mut github,
      git: &mut sandbox.adapter,
      orca: &mut orca,
      host: &mut host,
      notifier: &mut notifier,
    },
    worksteal_runtime::PortRequest::StartPrepared { order: Box::new(order), worktree },
  );
  assert!(matches!(
    result,
    worksteal_runtime::RuntimeInput::Delivery(worksteal_runtime::DeliveryInput {
      outcome: DeliveryOutcome::Launched { .. },
      ..
    })
  ));
  assert_eq!(orca.distinct_starts(), 1);
  assert_eq!(sandbox.git(&child, &["rev-parse", "HEAD"]), head);
  assert_eq!(fs::read(child.join("README.md")).unwrap(), b"modified");
  assert_eq!(fs::read(child.join("untracked")).unwrap(), b"unsaved");
}

#[path = "shell/support.rs"]
pub mod support;

#[test]
fn sc_017_018_confirm_the_worktree_before_committing_the_handover() {
  use support::{RepoSpec, World, env, repo};
  use worksteal_domain::{EscalationReason, OrcaWorkerStatus, TaskState, TimestampSecs};
  use worksteal_runtime::{
    ControlInput, HeartbeatInput, LieutenantNotice, OrcaStatusSample, PoolControl, PortBundle, RuntimeInput,
    SyncDriver, TimerInput, WorktreeActivity,
  };

  #[derive(Clone, Copy)]
  enum Recovery {
    Unlock,
    Clean,
    Push,
    StillLocked,
  }
  enum Change {
    Lock,
    Redirect,
    BeforeRetry(Recovery),
    None,
  }
  fn round(world: &mut World, sandbox: &mut Sandbox) {
    let driver = SyncDriver::new(world.config_path(), env());
    let report = driver.drive(
      world.core.as_mut().unwrap(),
      &mut PortBundle {
        git: &mut sandbox.adapter,
        orca: &mut world.orca,
        github: &mut world.github,
        notifier: &mut world.notifier,
        host: &mut world.host,
      },
      &worksteal_runtime::FakeClock::new(TimestampSecs::new(world.now)),
      RuntimeInput::Timer(TimerInput::ScheduleRound),
    );
    assert!(report.fatal.is_none(), "{report:?}");
  }
  fn check_recovery(
    world: &mut World,
    sandbox: &mut Sandbox,
    child: &Path,
    prior: &worksteal_runtime::DispatchRecord,
    recovery: Recovery,
  ) {
    let next_epoch = world.next_epoch();
    world.boot();
    let owner = world.core().view().dispatches().find(|r| r.task == prior.task).unwrap();
    assert_eq!((owner.epoch, owner.worktree.as_ref()), (prior.epoch, Some(&wt(child))));
    assert!(owner.dispatch.is_some());
    let lock = sandbox.git_path(child, "index.lock");
    if matches!(recovery, Recovery::Unlock) {
      fs::remove_file(lock).unwrap();
    }
    world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo: repo("o/r"),
      worker: prior.worker.clone(),
      epoch: prior.epoch,
      status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
      activity: WorktreeActivity::default(),
    }));
    world.control(ControlInput::Task(worksteal_runtime::TaskControl::RecoverEscalated {
      repo: repo("o/r"),
      task: prior.task.clone(),
    }));
    round(world, sandbox);
    round(world, sandbox);
    let notices =
      world.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::Handover { .. })).count();
    if matches!(recovery, Recovery::StillLocked) {
      assert_eq!(world.state("o/r", &prior.task), TaskState::Escalated);
      assert_eq!((world.orca.distinct_starts(), notices), (1, 0));
    } else {
      let owner = world.core().view().dispatches().find(|r| r.task == prior.task).unwrap();
      let tree = owner.worktree.as_ref().unwrap().as_path();
      assert_eq!(owner.epoch.get(), next_epoch);
      assert_eq!((world.orca.distinct_starts(), notices), (2, 1));
      assert_eq!(tree == child, matches!(recovery, Recovery::Unlock));
      assert_eq!(tree.join("local.txt").exists(), !matches!(recovery, Recovery::Clean));
      assert_eq!(tree.join("untracked").exists(), matches!(recovery, Recovery::Unlock));
    }
  }

  for change in [
    Change::Lock,
    Change::Redirect,
    Change::BeforeRetry(Recovery::Unlock),
    Change::BeforeRetry(Recovery::Clean),
    Change::BeforeRetry(Recovery::Push),
    Change::BeforeRetry(Recovery::StillLocked),
    Change::None,
  ] {
    let mut sandbox = Sandbox::new();
    let mut world = World::start(&[RepoSpec::new("o/r", 1)], false);
    let item = world.enqueue("o/r", &[83]);
    round(&mut world, &mut sandbox);
    let worker = world.task_worker("o/r", &item);
    let epoch = world.lease_epoch("o/r", &item).unwrap();
    let prior = world.core().view().dispatches().find(|r| r.task == item).unwrap().clone();
    let child = fs::read_dir(sandbox.root.join("ws")).unwrap().next().unwrap().unwrap().path();
    sandbox.commit(&child, "local.txt");
    fs::write(child.join("README.md"), "modified").unwrap();
    fs::write(child.join("untracked"), "unsaved").unwrap();
    let head = sandbox.git(&child, &["rev-parse", "HEAD"]);
    world.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo: repo("o/r"),
      worker: worker.clone(),
      epoch,
      status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
      activity: WorktreeActivity::default(),
    }));
    world.control(ControlInput::Pool(PoolControl::RecoverWorker { repo: repo("o/r"), worker }));
    world.advance(3600);
    world.timer(TimerInput::CooldownSweep);
    round(&mut world, &mut sandbox);
    assert_eq!(world.state("o/r", &item), TaskState::Queued);
    let before = world.next_epoch();
    let mut preserved = child.clone();
    match change {
      | Change::Lock => fs::write(sandbox.git_path(&child, "index.lock"), "held").unwrap(),
      | Change::Redirect => {
        let other = sandbox.child(77);
        sandbox.commit(&other, "other.txt");
        preserved = sandbox.root.join("ws").join("preserved");
        sandbox.git(
          &sandbox.root.join("clone"),
          &["worktree", "move", child.to_str().unwrap(), preserved.to_str().unwrap()],
        );
        std::os::unix::fs::symlink(other, &child).unwrap();
      },
      | Change::BeforeRetry(recovery) => {
        world.orca.set_lookup_unavailable(true);
        round(&mut world, &mut sandbox);
        world.orca.set_lookup_unavailable(false);
        if matches!(recovery, Recovery::Clean | Recovery::Push) {
          sandbox.git(&child, &["restore", "README.md"]);
          fs::remove_file(child.join("untracked")).unwrap();
          if matches!(recovery, Recovery::Clean) {
            sandbox.git(&child, &["reset", "--hard", "origin/main"]);
          } else {
            sandbox.git(&child, &["push", "-u", "origin", "HEAD"]);
          }
        } else {
          fs::write(sandbox.git_path(&child, "index.lock"), "held").unwrap();
        }
        world.advance(3600);
      },
      | Change::None => {},
    }
    round(&mut world, &mut sandbox);
    let handovers = world
      .notifier
      .delivered()
      .iter()
      .filter(|notice| matches!(notice.body, LieutenantNotice::Handover { .. }))
      .count();
    if !matches!(change, Change::None) {
      assert_eq!(world.state("o/r", &item), TaskState::Escalated);
      assert_eq!(world.next_epoch(), before + u64::from(matches!(change, Change::BeforeRetry(_))));
      assert_eq!(world.orca.distinct_starts(), 1);
      assert_eq!(handovers, 0);
      assert!(world.notifier.delivered().iter().any(|notice| matches!(
        notice.body,
        LieutenantNotice::Escalated { reason: EscalationReason::UnpushedDiffUnsafe, .. }
      )));
    } else {
      assert!(world.lease_epoch("o/r", &item).is_some_and(|current| current > epoch));
      assert_eq!(world.orca.distinct_starts(), 2);
      assert_eq!(handovers, 1);
    }
    if !matches!(change, Change::BeforeRetry(Recovery::Clean | Recovery::Push)) {
      assert_eq!(sandbox.git(&preserved, &["rev-parse", "HEAD"]), head);
      assert_eq!(fs::read(preserved.join("README.md")).unwrap(), b"modified");
      assert_eq!(fs::read(preserved.join("untracked")).unwrap(), b"unsaved");
    }
    if let Change::BeforeRetry(recovery) = change {
      assert_eq!(world.core().view().dispatches().find(|r| r.task == item).unwrap().epoch, epoch);
      check_recovery(&mut world, &mut sandbox, &child, &prior, recovery);
    }
  }
}
