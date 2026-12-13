//! REV47-001：`orca_run_changed`（終了コード 3）で止まった本番のデーモンを、デーモンを止めた状態の
//! `acknowledge-orca-run` で回復する。デーモンが稼働中（本番の排他ロックを持つ）なら DB に触れずに 3。回復では
//! 旧担当の不在・終了を確認し、次回割当の dispatch を SQLite に確定する。

use worksteal_runtime::{
  InstanceLock, OrcaRunBinding, PortError, PortErrorKind, ReadOnlySnapshot, SocketPath, SqliteStore, StoredMeta,
};

use crate::support::{
  ConfigSpec, Daemon, REPO, RUN_ID, Scratch, bytes, code, fake_command, fake_commands, seed_with_failed_launch, stderr,
  stdout, worksteal, write_config,
};

#[test]
fn sc_035_acknowledging_the_changed_run_recovers_an_unstarted_launch() {
  recover_old_launch(RecoveryCase::NotStarted);
}

#[test]
fn sc_035_acknowledging_the_changed_run_waits_for_the_previous_worker_to_exit() {
  recover_old_launch(RecoveryCase::Exited);
}

#[test]
fn sc_035_saved_path_must_still_be_the_registered_worktree() {
  recover_old_launch(RecoveryCase::SavedPath);
}

#[test]
fn sc_035_two_run_changes_before_recording_the_gate_never_repeat_the_start() {
  recover_old_launch(RecoveryCase::GateReceipt);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecoveryCase {
  NotStarted,
  Exited,
  SavedPath,
  GateReceipt,
}

fn recover_old_launch(case: RecoveryCase) {
  let was_started = case != RecoveryCase::NotStarted;
  let dir = Scratch::new();
  let config = write_config(
    &dir,
    &ConfigSpec { production: true, extra: "", repo_extra: "    retry:\n      backoff_secs: [1, 1]\n" },
  );
  if case == RecoveryCase::GateReceipt {
    let yaml = std::fs::read_to_string(&config).unwrap().replace(
      "  caller_handle:",
      &format!("  start_gate_command: {}\n  caller_handle:", dir.join("bin/test-gate").display()),
    );
    std::fs::write(&config, yaml).unwrap();
  }
  let db = dir.join("s/ws.db");
  std::fs::create_dir_all(dir.join("s")).expect("db dir");
  let mut store = SqliteStore::open(&db, 1_000).expect("open");
  assert_eq!(store.bind_orca_run("run_previous").expect("bind"), OrcaRunBinding::Recorded);
  drop(store);
  let unavailable = PortError::new(PortErrorKind::Unavailable, "the orca runtime is down");
  let seeded = seed_with_failed_launch(&config, 71, unavailable);
  let [(task, epoch)] = seeded.as_slice() else { panic!("one leased task with a failed launch") };
  let (_, shell) = ReadOnlySnapshot::load(&db).expect("read dispatch history");
  let [prior] = shell.dispatches.as_slice() else { panic!("one dispatch attempt") };
  assert_eq!((&prior.task, prior.epoch), (task, *epoch));
  assert!(prior.dispatch.is_none() && prior.worktree.is_none());
  let cases = r#"*'run-current'*) cat '@DIR@/current-run' ;;
*'task-list'*'--run=run_previous'*)
  cat '@DIR@/old-tasks' || exit 1 ;;
*'worker-list'*'--run=run_previous'*) printf '{"ok":true,"result":{"workers":[{"taskId":"task_old","dispatchId":"ctx_old"}],"page":{"hasMore":false}}}\n' ;;
*'worker-show'*'--dispatch=ctx_old'*) cat '@DIR@/old-show' ;;
*'worker-stop'*'--dispatch=ctx_old'*|*'orchestration send '*) printf '{"ok":true,"result":{}}\n' ;;
*'task-list'*'--run=run_e2e'*) printf '{"ok":true,"result":{"runId":"run_e2e","count":0,"tasks":[]}}\n' ;;
*'worker-start --from='*) cat >/dev/null; printf '{"ok":true,"result":{"dispatchId":"ctx_recovered"}}\n' ;;"#;
  let evidence = dir.join("old-tasks");
  let (bin, log) =
    crate::support::fake_commands_with_orca(&dir, &cases.replace("@DIR@", &dir.path().display().to_string()));
  let current_run = |run: &str| {
    std::fs::write(dir.join("current-run"), format!(r#"{{"ok":true,"result":{{"runId":"{run}"}}}}"#)).unwrap()
  };
  current_run(RUN_ID);
  fake_command(&bin, &log, "test-gate", "exit 0");
  let config_arg = config.display().to_string();
  let cli = |args: &[&str]| worksteal(&dir, Some(&bin), &[]).args(args).output().expect("worksteal");
  let acknowledge = |extra: &[&str]| cli(&[&["acknowledge-orca-run", "--config", &config_arg][..], extra].concat());

  let work_dir = dir.join("w").display().to_string();
  let lock = InstanceLock::acquire(&SocketPath::for_work_dir(&work_dir).expect("socket")).expect("lock");
  let before = (bytes(&db), bytes(&dir.join("s/ws.db-wal")));
  let refused = acknowledge(&[]);
  assert_eq!(code(&refused), 3, "a running daemon holds the lock: {}", stderr(&refused));
  assert!(stderr(&refused).contains("the daemon is running"), "{}", stderr(&refused));
  assert_eq!((bytes(&db), bytes(&dir.join("s/ws.db-wal"))), before, "the database is untouched");
  drop(lock);
  let stored = ReadOnlySnapshot::inspect(&db).expect("inspect");
  assert_eq!(
    stored,
    StoredMeta { orca_run_id: Some("run_previous".into()), open_launches: 1, open_interrupts: 0, identified_stops: 0 }
  );

  let stopped = cli(&["daemon", "--config", &config_arg]);
  assert_eq!(code(&stopped), 3, "{}", stderr(&stopped));
  assert!(stderr(&stopped).contains("\"code\":\"orca_run_changed\""), "{}", stderr(&stopped));
  assert!(stderr(&stopped).contains("acknowledge-orca-run"), "the error names the recovery: {}", stderr(&stopped));

  // 偽 Orca は最初、旧 Run の task-list に答えられない。起動・行の打ち切りをどちらもしない。
  let held = acknowledge(&[]);
  assert_eq!(code(&held), 3, "{}", stderr(&held));
  assert!(stderr(&held).contains("recovery held"));
  assert_eq!(ReadOnlySnapshot::inspect(&db).expect("held"), stored);
  assert_eq!(code(&cli(&["daemon", "--config", &config_arg])), 3);
  assert!(
    !std::fs::read_to_string(log.join("orca.args")).expect("calls").contains("orchestration worker-start --from")
  );
  // 旧 Run を完全に読めるようにし、同じタスクをもう一度照合する。
  let old_tree = was_started.then(|| {
    let key = &shell.outbox.iter().find(|row| row.is_launch()).expect("launch").key;
    let marker = worksteal_runtime::OrcaCliAdapter::idempotency_marker(key);
    let listing =
      r#"{"ok":true,"result":{"runId":"run_previous","count":1,"tasks":[{"id":"task_old","title":"@MARKER@"}]}}"#
        .replace("@MARKER@", &marker);
    std::fs::write(&evidence, listing).expect("old task");
    let show = dir.join("old-show");
    for verdict in ["unknown", "live"] {
      let response =
        r#"{"ok":true,"result":{"projection":{"outcome":"succeeded","liveness":{"verdict":"@VERDICT@"}}}}"#
          .replace("@VERDICT@", verdict);
      std::fs::write(&show, response).expect("worker projection");
      assert_eq!(code(&acknowledge(&[])), 3, "{verdict}");
      assert_eq!(ReadOnlySnapshot::inspect(&db).expect("held"), stored);
    }
    assert!(
      !std::fs::read_to_string(log.join("orca.args")).expect("calls").contains("orchestration worker-start --from")
    );
    std::fs::write(show, r#"{"ok":true,"result":{"projection":{"liveness":{"verdict":"exited"}}}}"#)
      .expect("confirmed exit");
    let branch = format!("old-prefix-{}-e{}", task.as_str()[18..].to_ascii_lowercase(), epoch.get());
    (dir.join("w/worktrees").join(crate::support::ORCA_REPO_ID).join(&branch), branch)
  });
  if !was_started {
    std::fs::write(evidence, r#"{"ok":true,"result":{"runId":"run_previous","count":0,"tasks":[]}}"#)
      .expect("complete old run");
  }
  setup_clone(&dir, &bin);
  if let Some((tree, branch)) = &old_tree {
    let missing = acknowledge(&[]);
    assert_eq!(code(&missing), 3, "a confirmed exit still needs its worktree");
    std::fs::create_dir_all(tree.parent().expect("root")).expect("child root");
    run_git(
      &dir,
      &[
        "-C",
        "clone",
        "worktree",
        "add",
        "-q",
        "--track",
        "-b",
        branch,
        tree.to_str().expect("path"),
        "refs/remotes/origin/main",
      ],
    );
    let saved_tree = dir.join("saved-old-tree");
    std::fs::rename(tree, &saved_tree).expect("preserve the old tree");
    run_git(&dir, &["init", "-q", tree.to_str().expect("path")]);
    let foreign = acknowledge(&[]);
    assert_eq!(code(&foreign), 3, "another repository occupies the registered directory");
    assert_eq!(ReadOnlySnapshot::inspect(&db).expect("held"), stored);
    std::fs::rename(tree, dir.join("other-repo")).expect("preserve the other repository");
    std::fs::rename(saved_tree, tree).expect("restore the registered tree");
    if case == RecoveryCase::SavedPath {
      use worksteal_runtime::{CommitBatch, CommitSink, WorktreePath};
      let mut delivery = prior.clone();
      delivery.worktree = Some(WorktreePath::parse(tree).unwrap());
      delivery.dispatch = Some(worksteal_runtime::DispatchId::parse("ctx_old").unwrap());
      SqliteStore::open(&db, 1000)
        .unwrap()
        .persist_side(
          &CommitBatch { dispatches: vec![delivery], ..Default::default() },
          worksteal_domain::TimestampSecs::new(1),
        )
        .unwrap();
      let other = dir.join("other-registered");
      run_git(&dir, &["-C", "clone", "worktree", "add", "-qb", "unrelated", other.to_str().unwrap(), "HEAD"]);
      let moved = dir.join("moved-original");
      run_git(&dir, &["-C", "clone", "worktree", "move", tree.to_str().unwrap(), moved.to_str().unwrap()]);
      std::fs::rename(&other, tree).unwrap();
      assert_eq!(code(&acknowledge(&[])), 3, "same Git repository but registered elsewhere");
      assert_eq!(ReadOnlySnapshot::inspect(&db).unwrap(), stored);
      std::fs::rename(tree, other).unwrap();
      run_git(&dir, &["-C", "clone", "worktree", "move", moved.to_str().unwrap(), tree.to_str().unwrap()]);
    }
    run_git(&dir, &["-C", tree.to_str().unwrap(), "switch", "-qc", "different-branch"]);
    assert_eq!(code(&acknowledge(&[])), 3, "candidate branch exists but the worktree has switched branches");
    assert_eq!(ReadOnlySnapshot::inspect(&db).unwrap(), stored);
    run_git(&dir, &["-C", tree.to_str().unwrap(), "switch", "-q", branch]);
    if case == RecoveryCase::Exited {
      let moved = dir.join("original-with-edits");
      std::fs::write(tree.join("draft"), "keep this change").unwrap();
      run_git(&dir, &["-C", "clone", "worktree", "move", tree.to_str().unwrap(), moved.to_str().unwrap()]);
      run_git(&dir, &["-C", moved.to_str().unwrap(), "branch", "-m", "preserved-original"]);
      run_git(&dir, &["-C", "clone", "worktree", "add", "-q", "-b", "replacement", tree.to_str().unwrap(), "HEAD"]);
      assert_eq!(code(&acknowledge(&[])), 3, "replacement at the old name after the original branch was renamed");
      assert_eq!(ReadOnlySnapshot::inspect(&db).unwrap(), stored);
      assert_eq!(std::fs::read_to_string(moved.join("draft")).unwrap(), "keep this change");
      run_git(
        &dir,
        &["-C", "clone", "worktree", "move", tree.to_str().unwrap(), dir.join("replacement").to_str().unwrap()],
      );
      run_git(&dir, &["-C", moved.to_str().unwrap(), "branch", "-m", branch]);
      run_git(&dir, &["-C", "clone", "worktree", "move", moved.to_str().unwrap(), tree.to_str().unwrap()]);
      std::fs::rename(tree.join("draft"), dir.join("saved-draft")).unwrap();
    }
  }
  if case == RecoveryCase::NotStarted {
    let incomplete =
      r#"{"ok":true,"result":{"runId":"run_previous","count":0,"tasks":[],"page":{"nextCursor":"next"}}}"#;
    std::fs::write(dir.join("old-tasks"), incomplete).unwrap();
    let held = acknowledge(&[]);
    assert_eq!(code(&held), 3, "unread continuation; stdout={}", stdout(&held));
    assert_eq!(ReadOnlySnapshot::inspect(&db).unwrap(), stored);
    std::fs::write(dir.join("old-tasks"), r#"{"ok":true,"result":{"runId":"run_previous","count":0,"tasks":[]}}"#)
      .unwrap();
    let unconfirmed = acknowledge(&[]);
    assert_eq!(code(&unconfirmed), 3, "empty listing cannot prove not-started; stdout={}", stdout(&unconfirmed));
    assert!(stderr(&unconfirmed).contains("worksteal confirm-not-started"), "{}", stderr(&unconfirmed));
    assert_eq!(ReadOnlySnapshot::inspect(&db).unwrap(), stored);
    let key_arg = format!("spawn:{REPO}:{}:{}", task.as_str(), epoch.get());
    let wildcard_flag = cli(&["confirm-not-started", "--config", &config_arg, "--all"]);
    assert_eq!(code(&wildcard_flag), 64, "--all must be rejected");
    let wildcard_key = cli(&["confirm-not-started", "--config", &config_arg, "--key", "spawn:*"]);
    assert_eq!(code(&wildcard_key), 64, "wildcard key must be rejected");
    let before_dry = bytes(&db);
    let dry = cli(&["confirm-not-started", "--config", &config_arg, "--key", &key_arg, "--dry-run", "--json"]);
    assert_eq!(code(&dry), 0, "{}", stderr(&dry));
    assert!(stdout(&dry).contains("\"status\":\"would_confirm\""), "{}", stdout(&dry));
    assert_eq!(bytes(&db), before_dry, "--dry-run must have zero side effects");
    let confirmed = cli(&["confirm-not-started", "--config", &config_arg, "--key", &key_arg, "--json"]);
    assert_eq!(code(&confirmed), 0, "{}", stderr(&confirmed));
    assert!(stdout(&confirmed).contains("\"status\":\"confirmed\""), "{}", stdout(&confirmed));
    assert!(stderr(&confirmed).contains("\"event\":\"operator_confirmed_not_started\""), "{}", stderr(&confirmed));
    let idempotent = cli(&["confirm-not-started", "--config", &config_arg, "--key", &key_arg, "--json"]);
    assert_eq!(code(&idempotent), 0, "{}", stderr(&idempotent));
    assert!(stdout(&idempotent).contains("\"status\":\"already_confirmed\""), "{}", stdout(&idempotent));
  }
  let recovered = acknowledge(&[]);
  assert_eq!(code(&recovered), 0, "{}", stderr(&recovered));
  if case == RecoveryCase::GateReceipt {
    assert!(stdout(&recovered).contains("record_start_pending"));
    assert_eq!(ReadOnlySnapshot::inspect(&db).unwrap().open_launches, 1);
    current_run("run_third");
    std::fs::remove_file(dir.join("old-tasks")).unwrap();
    let before = std::fs::read_to_string(log.join("orca.args")).unwrap();
    let carried = acknowledge(&["--json"]);
    assert_eq!(code(&carried), 0, "{}", stderr(&carried));
    assert!(stdout(&carried).contains("\"record_start_pending\":true"));
    let after = std::fs::read_to_string(log.join("orca.args")).unwrap();
    assert!(!after[before.len()..].contains("task-list"));
    finish_assignment(&dir, &config, &bin, Some(prior.started_at.get() + 6));
    finish_assignment(&dir, &config, &bin, Some(prior.started_at.get() + 6));
    let snapshot = ReadOnlySnapshot::load(&db).unwrap().1;
    assert_eq!(
      ReadOnlySnapshot::inspect(&db).unwrap(),
      StoredMeta { orca_run_id: Some("run_third".into()), open_launches: 0, open_interrupts: 0, identified_stops: 0 }
    );
    assert_eq!(snapshot.dispatches[0].dispatch.as_ref().unwrap().as_str(), "ctx_old");
    assert_eq!(
      std::fs::read_to_string(log.join("test-gate.args"))
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("record-start"))
        .count(),
      1
    );
    assert!(!std::fs::read_to_string(log.join("orca.args")).unwrap().contains("worker-start --from"));
    return;
  }
  let listed = if case == RecoveryCase::NotStarted {
    "orca_run=acknowledged dead_lettered=0\n".to_string()
  } else {
    format!(
      "orca_run=acknowledged dead_lettered=1\ndead_letter repo={REPO} task_id={} epoch={} effect_type=SpawnWorker \
       previous_status=failed_retry attempts=0\n",
      task.as_str(),
      epoch.get()
    )
  };
  assert_eq!(stdout(&recovered), listed);
  assert!(!stdout(&recovered).contains("/tmp") && !stdout(&recovered).contains("/Users/"), "no path is printed");
  let stored = ReadOnlySnapshot::inspect(&db).expect("inspect");
  assert_eq!(
    stored,
    StoredMeta { orca_run_id: Some(RUN_ID.into()), open_launches: 0, open_interrupts: 0, identified_stops: 0 }
  );
  let body = bytes(&db);
  if case == RecoveryCase::NotStarted {
    assert!(
      body.windows(27).any(|w| w == b"OperatorConfirmedNotStarted"),
      "the explicit operator confirmation audit row is stored"
    );
  } else {
    assert!(body.windows(19).any(|w| w == b"OrcaRunAcknowledged"), "the audit row and the dead letter are stored");
  }

  let repeated = acknowledge(&["--json"]);
  assert_eq!(code(&repeated), 0, "{}", stderr(&repeated));
  assert_eq!(stdout(&repeated), "{\"orca_run\":\"unchanged\",\"dead_lettered\":0,\"launches\":[]}\n");

  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), false);
  let status = cli(&["status", "--socket", &daemon.socket_arg(), "--json"]);
  assert_eq!(code(&status), 0, "{}", stderr(&status));
  let live = acknowledge(&[]);
  assert_eq!(code(&live), 3, "the running daemon refuses an offline acknowledgement: {}", stderr(&live));
  let control = |args: &[&str]| cli(&[args, &["--config", &config_arg, "--repo", REPO]].concat());
  assert_eq!(code(&control(&["pause"])), 0);
  let counts = || stdout(&cli(&["status", "--config", &config_arg, "--json"]));
  let after_restart = counts();
  if after_restart.contains("\"Assigned\":1") {
    let status = control(&[
      "report-status",
      "--task",
      task.as_str(),
      "--epoch",
      &epoch.get().to_string(),
      "--request-action",
      "force-push",
    ]);
    assert_eq!(code(&status), 0, "{} {}", counts(), stderr(&status));
  }
  if counts().contains("\"Escalated\":1") {
    assert_eq!(code(&control(&["recover-task", "--task", task.as_str()])), 0);
  }
  let available = counts();
  assert!(available.contains("\"Queued\":1") || (was_started && available.contains("\"Cooldown\":1")), "{available}");
  assert_eq!(code(&control(&["resume"])), 0);
  assert_eq!(daemon.stop(), 0);
  finish_assignment(&dir, &config, &bin, None);
  let (_, shell) = ReadOnlySnapshot::load(&db).expect("new epoch");
  assert!(
    shell.dispatches.iter().any(|d| d.task == *task
      && d.epoch > *epoch
      && d.dispatch.as_ref().is_some_and(|id| id.as_str() == "ctx_recovered")),
    "{shell:?}"
  );
  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &[]), false);
  assert_eq!(daemon.stop(), 0);
  let calls = std::fs::read_to_string(log.join("orca.args")).expect("fake orca calls");
  assert_eq!(calls.lines().filter(|line| line.contains("orchestration worker-start --from")).count(), 1);
  let (_, shell) = ReadOnlySnapshot::load(&db).expect("persisted dispatch");
  let [owner] = shell.dispatches.as_slice() else { panic!("one current owner") };
  assert!(owner.worktree.as_ref().is_some_and(|path| path.as_path().is_dir()));
  assert!(!shell.outbox.iter().any(|row| row.is_launch()));
}

// 実ホストの負荷や macOS 専用の sysctl に依存せず、同じ DB で通常の次回割当を行う。
fn finish_assignment(dir: &Scratch, config: &std::path::Path, bin: &std::path::Path, retry_due_at: Option<u64>) {
  use worksteal_domain::TimestampSecs;
  use worksteal_runtime::{
    ClockPort, DaemonPorts, EnvSnapshot, ProductionPorts, RuntimeInput, StartupOutcome, SyncDriver, SystemClock,
    TimerInput,
  };
  let env = EnvSnapshot::default();
  let mut core = StartupOutcome::boot(config, &env, crate::support::healthy_budget()).expect("rehydrate");
  let socket = SocketPath::for_work_dir(dir.join("w").to_str().expect("path")).expect("socket");
  let search = format!("{}:{}", bin.display(), crate::support::SYSTEM_PATH);
  let mut production = ProductionPorts::assemble_with(
    core.view().config(),
    &socket,
    search.as_ref(),
    Some(dir.join("home").display().to_string()),
  )
  .expect("production adapters");
  let driver = SyncDriver::new(config.to_owned(), env);
  for input in [
    RuntimeInput::Restarted,
    RuntimeInput::Timer(TimerInput::CooldownSweep),
    RuntimeInput::Timer(TimerInput::ScheduleRound),
    RuntimeInput::Timer(TimerInput::ScheduleRound),
  ] {
    let mut ports = production.bundle();
    let report = driver.drive(
      &mut core,
      &mut ports,
      &worksteal_runtime::FakeClock::new(TimestampSecs::new(
        retry_due_at.unwrap_or_else(|| SystemClock.now_secs().get() + 1),
      )),
      input,
    );
    assert!(report.fatal.is_none() && report.failures.is_empty(), "{report:?}");
  }
}

fn run_git(dir: &Scratch, args: &[&str]) {
  let out = std::process::Command::new("/usr/bin/git")
    .current_dir(dir.path())
    .env_clear()
    .env("HOME", dir.join("home"))
    .env("PATH", crate::support::SYSTEM_PATH)
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .args(args)
    .output()
    .expect("git");
  assert!(out.status.success(), "{}", stderr(&out));
}

fn setup_clone(dir: &Scratch, bin: &std::path::Path) {
  let git = |args: &[&str]| run_git(dir, args);
  git(&["init", "-q", "-b", "main", "clone"]);
  git(&[
    "-C",
    "clone",
    "-c",
    "user.name=e2e",
    "-c",
    "user.email=e2e@example.invalid",
    "commit",
    "-qm",
    "base",
    "--allow-empty",
  ]);
  git(&["-C", "clone", "remote", "add", "origin", "../remote.git"]);
  git(&["-C", "clone", "update-ref", "refs/remotes/origin/main", "HEAD"]);
  git(&["-C", "clone", "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
  std::fs::remove_file(bin.join("git")).expect("remove fake git");
  std::os::unix::fs::symlink("/usr/bin/git", bin.join("git")).expect("use isolated git clone");
}

#[test]
fn acknowledge_orca_run_rejects_usage_and_configuration_errors() {
  let dir = Scratch::new();
  let run = |args: &[&str]| worksteal(&dir, None, &[]).args(args).output().expect("worksteal");
  assert_eq!(code(&run(&["acknowledge-orca-run"])), 64, "--config is required");
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", "/a", "--config", "/b"])), 64);
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", "/a", "extra"])), 64);
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", "/a", "--bogus"])), 64);
  std::fs::write(dir.join("broken.yaml"), "daemon: [").expect("broken");
  let broken = dir.join("broken.yaml").display().to_string();
  assert_eq!(code(&run(&["acknowledge-orca-run", "--config", &broken])), 2);
  let config = write_config(&dir, &ConfigSpec { production: false, extra: "", repo_extra: "" });
  let no_handle = run(&["acknowledge-orca-run", "--config", &config.display().to_string()]);
  assert_eq!(code(&no_handle), 2, "orca.caller_handle is required: {}", stderr(&no_handle));
  assert!(!dir.join("s/ws.db").exists(), "no database is created");
}

/// RR47-003(b)：`orca run-current` が失敗したら、DB を開かずに 3 で終える（DB と `-wal` のバイト列は不変）。
#[test]
fn a_failing_run_current_exits_3_without_touching_the_database() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let db = dir.join("s/ws.db");
  std::fs::create_dir_all(dir.join("s")).expect("db dir");
  let mut store = SqliteStore::open(&db, 1_000).expect("open");
  assert_eq!(store.bind_orca_run("run_previous").expect("bind"), OrcaRunBinding::Recorded);
  drop(store);
  let unavailable = PortError::new(PortErrorKind::Unavailable, "the orca runtime is down");
  assert_eq!(seed_with_failed_launch(&config, 72, unavailable).len(), 1, "one leased task with a failed launch");
  let (bin, log) = fake_commands(&dir);
  fake_command(&bin, &log, "orca", "printf '{\"id\":\"r\",\"ok\":false,\"error\":{\"code\":\"down\"}}\\n'; exit 1");
  let wal = dir.join("s/ws.db-wal");
  let before = (bytes(&db), bytes(&wal));
  assert!(!before.0.is_empty(), "the database exists before the run");

  let run = || {
    worksteal(&dir, Some(&bin), &[])
      .args(["acknowledge-orca-run", "--config", &config.display().to_string()])
      .output()
      .expect("worksteal")
  };
  let failed = run();
  assert_eq!(code(&failed), 3, "{}", stderr(&failed));
  assert!(log.join("orca.args").exists(), "the fake orca was asked for the current run");
  assert_eq!((bytes(&db), bytes(&wal)), before, "the database is untouched");
  let stored = ReadOnlySnapshot::inspect(&db).expect("inspect");
  assert_eq!(
    stored,
    StoredMeta { orca_run_id: Some("run_previous".into()), open_launches: 1, open_interrupts: 0, identified_stops: 0 }
  );
  fake_command(&bin, &log, "orca", r#"printf '{"ok":true,"result":{"runId":"bad run"}}\n'"#);
  let invalid = run();
  assert_eq!(code(&invalid), 3);
  assert_eq!((bytes(&db), bytes(&wal)), before, "an invalid current run never opens SQLite");
}

#[test]
fn offline_commands_resolve_a_relative_database_from_the_daemon_work_dir() {
  let dir = Scratch::new();
  let config = write_config(&dir, &ConfigSpec { production: true, extra: "", repo_extra: "" });
  let yaml =
    std::fs::read_to_string(&config).expect("config").replace(dir.join("s/ws.db").to_str().expect("path"), "state.db");
  std::fs::write(&config, yaml).expect("relative config");
  let db = dir.join("w/state.db");
  let mut store = SqliteStore::open(&db, 1000).expect("db under work_dir");
  store.bind_orca_run("previous").expect("old binding");
  drop(store);
  let (bin, log) = fake_commands(&dir);
  fake_command(&bin, &log, "lsof", "exit 0");
  let run = |args: &[&str]| {
    worksteal(&dir, Some(&bin), &[])
      .current_dir(dir.path())
      .args(args)
      .args(["--config", config.to_str().expect("config")])
      .output()
      .expect("CLI")
  };
  let acknowledge = run(&["acknowledge-orca-run"]);
  assert_eq!(code(&acknowledge), 0, "{}", stderr(&acknowledge));
  assert_eq!(ReadOnlySnapshot::inspect(&db).expect("stored").orca_run_id.as_deref(), Some(RUN_ID));
  assert_eq!(code(&run(&["status", "--offline"])), 0);
  assert!(stdout(&run(&["doctor"])).contains("ok   database:"));
  assert!(!dir.join("state.db").exists());
}
