//! 設計書 §4.3：`verify-epoch`・`report-complete`・`report-status` は 0 と 1 以外をすべて拒否として扱う。
//! デーモン不在・応答しない偽サーバ・`v:2` の偽サーバでは終了コード 3。PR #42 CR #7：pre-push 防護が実際に呼ぶ
//! 同じ実行ファイルで、稼働中のデーモンに対し現行の世代は push を通し、旧い世代は止める。

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

use worksteal_domain::FencingEpoch;
use worksteal_runtime::{
  AbsoluteProgram, ChildWorktreeLayout, EnvVarName, GitWorktreeAdapter, GitWorktreePort, HostBudgetMonitor, RepoId,
  SocketPath, TaskUlid, WorktreePath,
};

use crate::support::{
  BIN, ConfigSpec, Daemon, REPO, Scratch, accept_within, code, fake_commands, run, seed_leased_tasks, stderr,
  worksteal, write_config,
};

const TASK: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

fn fenced(socket: &str) -> [Vec<String>; 3] {
  let common = ["--socket", socket, "--repo", REPO, "--task", TASK, "--epoch", "7"].map(str::to_string);
  let with = |name: &str, extra: &[&str]| {
    let mut args = vec![name.to_string()];
    args.extend(common.iter().cloned());
    args.extend(extra.iter().map(|s| s.to_string()));
    args
  };
  [with("verify-epoch", &[]), with("report-complete", &[]), with("report-status", &["--pr", "3"])]
}

fn run_all(dir: &Scratch, socket: &str) -> Vec<Output> {
  let handles: Vec<_> = fenced(socket)
    .into_iter()
    .map(|args| {
      let mut command = worksteal(dir, None, &[]);
      command.args(&args);
      thread::spawn(move || command.output().expect("run"))
    })
    .collect();
  handles.into_iter().map(|h| h.join().expect("join")).collect()
}

#[test]
fn an_absent_daemon_refuses_all_three_with_exit_code_3() {
  let dir = Scratch::new();
  let socket = dir.join("none.sock").display().to_string();
  for output in run_all(&dir, &socket) {
    assert_eq!(code(&output), 3, "{}", stderr(&output));
    assert!(stderr(&output).contains("daemon unreachable"));
    assert!(!stderr(&output).contains("/tmp"), "the socket path is not printed");
  }
}

/// 接続は受けるが応答しない偽サーバ（クライアントの応答待ち 15 秒で期限切れ）。3 本は並べて走らせる。
#[test]
fn a_silent_server_refuses_all_three_with_exit_code_3() {
  let dir = Scratch::new();
  let socket = dir.join("silent.sock");
  let listener = UnixListener::bind(&socket).expect("bind");
  let server = thread::spawn(move || {
    let mut held = Vec::new();
    for _ in 0..3 {
      held.push(accept_within(&listener, Duration::from_secs(30)));
    }
    thread::sleep(Duration::from_secs(20));
    drop(held);
  });
  for output in run_all(&dir, &socket.display().to_string()) {
    assert_eq!(code(&output), 3, "{}", stderr(&output));
    assert!(stderr(&output).contains("did not answer in time"));
  }
  server.join().expect("server");
}

/// `v:2` で答える偽サーバ（版ずれ）。`ok:true` と `verified:true` を返しても拒否する。応答を書いてすぐ閉じるので、
/// クライアントが読み始める前に相手が閉じる並び（macOS の `EINVAL`）も通る。
#[test]
fn a_version_2_server_is_refused_with_exit_code_3() {
  let dir = Scratch::new();
  let socket = dir.join("v2.sock");
  let listener = UnixListener::bind(&socket).expect("bind");
  let server = thread::spawn(move || {
    let answers: Vec<_> = (0..3)
      .map(|_| {
        let mut stream = accept_within(&listener, Duration::from_secs(30));
        thread::spawn(move || {
          let mut line = String::new();
          let _ = BufReader::new(&stream).read_line(&mut line);
          let id = line.split("\"id\":\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or("").to_string();
          let reply = format!("{{\"v\":2,\"id\":\"{id}\",\"ok\":true,\"result\":{{\"verified\":true}}}}\n");
          let _ = stream.write_all(reply.as_bytes());
          let _ = stream.flush();
        })
      })
      .collect();
    for answer in answers {
      let _ = answer.join();
    }
  });
  for output in run_all(&dir, &socket.display().to_string()) {
    assert_eq!(code(&output), 3, "{}", stderr(&output));
    assert!(stderr(&output).contains("another protocol version"), "{}", stderr(&output));
  }
  server.join().expect("server");
}

#[test]
fn usage_errors_exit_64_and_the_socket_is_found_from_the_environment_or_the_config() {
  let dir = Scratch::new();
  let base = ["--repo", REPO, "--task", TASK];
  let zero = run(&dir, &[&["verify-epoch", "--socket", "/tmp/x.sock", "--epoch", "0"][..], &base].concat());
  assert_eq!(code(&zero), 64, "epoch 0 is a usage error");
  let nowhere = run(&dir, &[&["verify-epoch", "--epoch", "7"][..], &base].concat());
  assert_eq!(code(&nowhere), 64, "no socket, no WORKSTEAL_SOCKET, no config");
  let missing = dir.join("env.sock").display().to_string();
  let from_env =
    worksteal(&dir, None, &[("WORKSTEAL_SOCKET", &missing)]).args(["verify-epoch", "--epoch", "7"]).args(base).output();
  assert_eq!(from_env.map(|o| code(&o)).ok(), Some(3), "WORKSTEAL_SOCKET is used (unreachable, not 64)");
  let config = write_config(&dir, &ConfigSpec { production: false, extra: "", repo_extra: "" });
  let config = config.display().to_string();
  let from_config = run(&dir, &[&["verify-epoch", "--config", &config, "--epoch", "7"][..], &base].concat());
  assert_eq!(code(&from_config), 3, "daemon.work_dir of --config is used (unreachable, not 64)");
  std::fs::write(dir.join("broken.yaml"), "daemon: [").expect("broken");
  let broken = dir.join("broken.yaml").display().to_string();
  let bad = run(&dir, &[&["verify-epoch", "--config", &broken, "--epoch", "7"][..], &base].concat());
  assert_eq!(code(&bad), 2, "an unreadable daemon.work_dir is a configuration error");
  for args in [&["verify-epoch"][..], &["report-status", "--request-action", "push-everything"], &["bogus"], &[]] {
    assert_eq!(code(&run(&dir, args)), 64, "{args:?}");
  }
  let help = run(&dir, &["--help"]);
  assert_eq!(code(&help), 0);
  assert!(crate::support::stdout(&help).contains("launchd-plist"));
}

/// 試験の `git`。利用者の全体設定（`core.hooksPath` など）を読まないよう、`HOME` を空のディレクトリにする。
fn git(home: &Path, dir: &Path, args: &[&str]) -> Output {
  Command::new("git")
    .current_dir(dir)
    .args(args)
    .env_remove("WORKSTEAL_SOCKET")
    .env("HOME", home)
    .env("XDG_CONFIG_HOME", home)
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_AUTHOR_NAME", "e2e")
    .env("GIT_AUTHOR_EMAIL", "e2e@example.invalid")
    .env("GIT_COMMITTER_NAME", "e2e")
    .env("GIT_COMMITTER_EMAIL", "e2e@example.invalid")
    .output()
    .expect("git")
}

fn git_ok(home: &Path, dir: &Path, args: &[&str]) {
  let output = git(home, dir, args);
  assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

/// 防護の世代を確かめる側。`--dry-run` のデーモンへソケットを差し替えるか、本番のデーモンの既定の経路
/// （`<work_dir>/worksteal.sock`）を使うか。
enum GuardTarget<'a> {
  Explicit(&'a Daemon),
  DefaultOf(&'a Path),
}

/// 実バイナリの `verify-epoch` を pre-push 防護から呼ぶ。防護は `install_push_guard` が書いた `--socket` だけで
/// デーモンを見つける（試験は `WORKSTEAL_SOCKET` を渡さない）。現行の世代は通り、旧い世代は止まる。
fn assert_push_guard(dir: &Scratch, seeded: &[(TaskUlid, FencingEpoch)], target: &GuardTarget<'_>) {
  let home = dir.join("git-home");
  std::fs::create_dir(&home).expect("private Git home");
  let root = std::fs::canonicalize(dir.path()).expect("canonical");
  let (task, current) = seeded.last().cloned().expect("two leased tasks");
  assert!(current.get() >= 2, "the second lease has a newer epoch than the first");
  let stale = FencingEpoch::new(current.get() - 1).expect("older epoch");
  git_ok(&home, &root, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
  git_ok(&home, &root, &["init", "-q", "-b", "main", "seed"]);
  std::fs::write(root.join("seed/README.md"), "seed\n").expect("write");
  git_ok(&home, &root.join("seed"), &["add", "."]);
  git_ok(&home, &root.join("seed"), &["commit", "-q", "-m", "seed"]);
  git_ok(&home, &root.join("seed"), &["push", "-q", "../remote.git", "main"]);
  git_ok(&home, &root, &["clone", "-q", "remote.git", "clone"]);
  let trees = root.join("trees");
  std::fs::create_dir_all(&trees).expect("trees");
  for (n, branch) in [(1, "current"), (2, "stale")] {
    let path = trees.join(format!("child-{n}"));
    git_ok(&home, &root.join("clone"), &["worktree", "add", "-q", "-b", branch, &path.display().to_string()]);
    std::fs::write(path.join(format!("{branch}.txt")), "x\n").expect("write");
    git_ok(&home, &path, &["add", "."]);
    git_ok(&home, &path, &["commit", "-q", "-m", branch]);
  }

  let search = std::env::var_os("PATH").expect("PATH");
  let env = vec![
    (EnvVarName::parse("PATH").expect("name"), search.to_string_lossy().into_owned()),
    (EnvVarName::parse("GIT_CONFIG_NOSYSTEM").expect("name"), "1".to_string()),
    (EnvVarName::parse("HOME").expect("name"), home.display().to_string()),
  ];
  let program = |name: &str| AbsoluteProgram::resolve(name, &search).expect("on PATH");
  let layout = ChildWorktreeLayout::new(
    WorktreePath::parse(&root.join("clone")).expect("clone"),
    WorktreePath::parse(&trees).expect("root"),
    "child-",
  )
  .expect("layout");
  // 防護の設置は `lsof` を呼ばない（アダプタの構築に絶対パスが要るだけ）。
  let lsof = AbsoluteProgram::fixed_or_resolve(Path::new(HostBudgetMonitor::LSOF_PATH), "lsof", &search)
    .unwrap_or_else(|_| program("true"));
  let work_dir = match target {
    | GuardTarget::Explicit(_) => root.join("work"),
    | GuardTarget::DefaultOf(work_dir) => work_dir.to_path_buf(),
  };
  std::fs::create_dir_all(&work_dir).expect("work dir");
  let adapter = GitWorktreeAdapter::new(program("git"), lsof, env, work_dir, BIN.into()).expect("adapter");
  let adapter = match target {
    | GuardTarget::Explicit(daemon) => {
      adapter.with_control_socket(&SocketPath::explicit(&daemon.socket).expect("socket"))
    },
    | GuardTarget::DefaultOf(_) => adapter,
  };
  let mut adapter = adapter.with_repo(RepoId::parse(REPO).expect("repo"), layout);
  let tree = |n: u8| WorktreePath::parse(&trees.join(format!("child-{n}"))).expect("tree");
  adapter.install_push_guard(&tree(1), &task, current).expect("guard with the current epoch");
  adapter.install_push_guard(&tree(2), &task, stale).expect("guard with an older epoch");

  let pushed = git(&home, &trees.join("child-1"), &["push", "origin", "HEAD:refs/heads/current"]);
  assert!(pushed.status.success(), "the current epoch passes: {}", String::from_utf8_lossy(&pushed.stderr));
  let refused = git(&home, &trees.join("child-2"), &["push", "origin", "HEAD:refs/heads/stale"]);
  assert!(!refused.status.success(), "the older epoch is refused");
  assert!(String::from_utf8_lossy(&refused.stderr).contains("rejected: StaleEpoch"));
  let refs = git(&home, &root.join("remote.git"), &["branch", "--list"]);
  let refs = String::from_utf8_lossy(&refs.stdout);
  assert!(refs.contains("current") && !refs.contains("stale"), "{refs}");
}

/// PR #42 CR #7：`--dry-run` のデーモンへソケットを差し替えた防護。
#[test]
fn the_real_push_guard_passes_the_current_epoch_and_stops_an_older_one() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: false, extra: "", repo_extra: "" });
  let seeded = seed_leased_tasks(&config, &[11, 12]);
  let daemon = Daemon::start(&dir, worksteal(&dir, None, &[]), true);
  assert_push_guard(&dir, &seeded, &GuardTarget::Explicit(&daemon));
  assert_eq!(daemon.stop(), 0);
}

/// REV47-011：偽の `orca` を使う本番のデーモンに、ソケットを差し替えない既定の経路（`<work_dir>/worksteal.sock`）の
/// 防護が届く。
#[test]
fn the_real_push_guard_reaches_a_production_daemon_through_the_default_socket() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let seeded = seed_leased_tasks(&config, &[13, 14]);
  let (bin, _log) = fake_commands(&dir);
  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), false);
  assert!(daemon.socket.ends_with("w/worksteal.sock"), "the production socket");
  assert_push_guard(&dir, &seeded, &GuardTarget::DefaultOf(&dir.join("w")));
  assert_eq!(daemon.stop(), 0);
}
