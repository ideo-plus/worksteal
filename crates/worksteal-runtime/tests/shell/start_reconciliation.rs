//! 送信した起動の照合と、起動前の照合で停止した配送の試行数を、別プロセスで同じ SQLite に戻って確かめる。

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::stop_during_orca::{ALPHA, BETA, clocked_orca, seed_retry};
use crate::support::{RepoSpec, World, env, healthy_budget, restart_daemon};
use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use worksteal_domain::TimestampSecs;
use worksteal_runtime::{
  FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, HostBudgetSample, IdempotencyKey, OrcaCliAdapter,
  PortBundle, RuntimeEnvelope, RuntimeInput, StartupOutcome, SyncDriver, WorktreePath,
};

const CHILD: &str = "WORKSTEAL_TEST_RESTART_AT";
const PROCESS_TEST: &str = "start_reconciliation::sc_035_an_empty_list_keeps_the_sent_start_pending";

fn reboot(root: &Path, now: u64) {
  let output = Command::new(std::env::current_exe().unwrap())
    .args(["--exact", PROCESS_TEST, "--test-threads=1"])
    .current_dir(root)
    .env(CHILD, now.to_string())
    .output()
    .unwrap();
  let stdout = String::from_utf8_lossy(&output.stdout);
  assert!(
    output.status.success() && stdout.contains("1 passed"),
    "{stdout}\n{}",
    String::from_utf8_lossy(&output.stderr)
  );
}

fn child_daemon(now: u64) {
  let root = std::env::current_dir().unwrap();
  let config = root.join("worksteal.yaml");
  let budget = healthy_budget();
  let core = StartupOutcome::boot(&config, &env(), budget).unwrap();
  let mut orca = clocked_orca(&root);
  let mut git = FakeGitWorktree::new(WorktreePath::parse(&root.join("worktrees")).unwrap());
  let mut github = FakeGitHub::new();
  let mut host = FakeHostBudget::new(HostBudgetSample {
    kern_num_files_ratio: budget.kern_num_files_ratio_permille,
    active_lean_builds: 0,
    active_apalache_runs: 0,
  });
  let mut notifier = FakeNotifier::new();
  let mut ports =
    PortBundle { github: &mut github, git: &mut git, host: &mut host, notifier: &mut notifier, orca: &mut orca };
  restart_daemon(core, &SyncDriver::new(config, env()), &mut ports, now);
}

#[derive(Debug, PartialEq, Eq)]
struct Delivery {
  key: String,
  status: String,
  attempts: u32,
  due: Option<u64>,
  error: Option<String>,
  dispatch: Option<String>,
  tree: Option<String>,
}

fn delivery(world: &World, repo: &str) -> Delivery {
  let db = Connection::open_with_flags(world.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
  db.query_row(
    "SELECT o.idempotency_key,o.status,o.attempt,o.next_at,o.last_error_code,d.dispatch_id,d.worktree_path
    FROM outbox_entries o JOIN worker_dispatches d USING (repo_id,task_key,epoch)
    WHERE o.effect_type='SpawnWorker' AND o.repo_id=?1",
    [repo],
    |r| {
      Ok(Delivery {
        key: r.get(0)?,
        status: r.get(1)?,
        attempts: r.get(2)?,
        due: r.get::<_, Option<i64>>(3)?.map(|secs| u64::try_from(secs).unwrap()),
        error: r.get(4)?,
        dispatch: r.get(5)?,
        tree: r.get(6)?,
      })
    },
  )
  .unwrap()
}

fn prepare(world: &mut World, prior: u32) {
  world.core = None;
  let db = world.raw();
  db.execute(
    "UPDATE outbox_entries SET attempt=CASE repo_id WHEN ?1 THEN ?2 ELSE 1 END,next_at=?3
    WHERE effect_type='SpawnWorker' AND status='failed_retry'",
    rusqlite::params![ALPHA, prior, i64::try_from(world.now).unwrap()],
  )
  .unwrap();
  let key = IdempotencyKey::parse(&delivery(world, ALPHA).key).unwrap();
  let marker = OrcaCliAdapter::idempotency_marker(&key);
  let root = world.dir.path();
  fs::write(root.join("clock"), "0\n").unwrap();
  fs::write(
    root.join("listing"),
    json!({"runId":"run_clock","count":1,"tasks":[{"id":"old","title":marker}]}).to_string(),
  )
  .unwrap();
}

fn calls(root: &Path) -> String {
  fs::read_to_string(root.join("calls")).unwrap()
}

#[test]
fn sc_035_an_empty_list_keeps_the_sent_start_pending() {
  if let Some(now) = std::env::var_os(CHILD) {
    return child_daemon(now.to_str().unwrap().parse().unwrap());
  }
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1), RepoSpec::new(BETA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  seed_retry(&mut world, BETA, 78);
  prepare(&mut world, 1);
  let root = world.dir.path();
  fs::write(root.join("lose"), "").unwrap();
  fs::write(root.join("hidden"), "").unwrap();
  let key = delivery(&world, ALPHA).key;
  reboot(root, world.now);
  let first = delivery(&world, ALPHA);
  let mut unseen = Vec::new();
  // 送信直後の空一覧に続き、期限を 2 回越えても印が見えない。
  for _ in 0..2 {
    reboot(root, delivery(&world, ALPHA).due.unwrap());
    unseen.push((delivery(&world, ALPHA), delivery(&world, BETA), calls(root)));
  }
  fs::remove_file(root.join("hidden")).unwrap();
  fs::write(root.join("gate-down"), "").unwrap();
  reboot(root, delivery(&world, ALPHA).due.unwrap());
  let located = delivery(&world, ALPHA);
  let held = delivery(&world, BETA);
  let before_record = calls(root);
  fs::remove_file(root.join("gate-down")).unwrap();
  reboot(root, located.due.unwrap());
  let alpha = delivery(&world, ALPHA);
  let beta = delivery(&world, BETA);
  let starts = fs::read_to_string(root.join("starts")).unwrap();
  let trace = calls(root);
  eprintln!(
    "first={first:?}\nunseen={unseen:?}\nlocated={located:?}, beta={held:?}\nstarts={starts:?} calls={trace:?}\nfinal={alpha:?} {beta:?}"
  );
  assert_eq!(first.attempts, 2);
  assert!(first.tree.is_some());
  for (row, sibling, trace) in unseen {
    assert_eq!(row.key, key);
    assert_eq!(row.tree, first.tree);
    assert_eq!(
      (row.status.as_str(), row.attempts, row.error.as_deref(), row.dispatch),
      ("failed_retry", 2, Some("OrcaStartUnconfirmed"), None)
    );
    assert_eq!((sibling.status.as_str(), sibling.attempts, sibling.dispatch), ("failed_retry", 1, None));
    assert_eq!(trace.lines().filter(|v| *v == "start").count(), 1);
  }
  assert_eq!(
    (located.error.as_deref(), located.dispatch.as_deref(), located.attempts),
    (Some("GateRecordPendingLocated"), Some("ctx_clock"), 2)
  );
  assert_eq!(held.attempts, 1);
  assert_eq!(before_record.lines().filter(|v| *v == "start").count(), 1);
  assert_eq!(starts, "alpha\nbeta\n");
  let titles = fs::read_to_string(root.join("start-titles")).unwrap();
  let markers: Vec<_> = titles.lines().map(|title| title.split_whitespace().next().unwrap()).collect();
  let expected =
    [&alpha, &beta].map(|row| OrcaCliAdapter::idempotency_marker(&IdempotencyKey::parse(&row.key).unwrap()));
  assert_eq!(markers, expected);

  assert_eq!(trace, "list\nstart\nlist\nlist\nlist\nlist\nworkers\nrecord-failed\nrecord\nlist\nstart\n");
  assert_eq!((&alpha.key, &alpha.tree), (&key, &first.tree));
  assert_eq!((alpha.status.as_str(), alpha.attempts, alpha.dispatch.as_deref()), ("delivered", 2, Some("ctx_clock")));
  assert_eq!((beta.status.as_str(), beta.attempts, beta.dispatch.as_deref()), ("delivered", 2, Some("ctx_sibling")));
  reboot(root, world.now + 1000);
  assert_eq!((delivery(&world, ALPHA), delivery(&world, BETA), calls(root)), (alpha, beta, trace));
}

fn seed_existing_worktree_order(world: &World) {
  let path = world.dir.path().join("worktrees/child-1");
  let tree = json!({"kind":"Existing", "path":path});
  assert_eq!(world.raw().execute(
    "UPDATE outbox_entries SET payload_json=json_set(payload_json,'$.worktree',json(?1)) WHERE effect_type='SpawnWorker'",
    [tree.to_string()],
  ).unwrap(), 1);
}

#[test]
fn sc_035_handover_lookup_found_at_stop_returns_unused_reservation() {
  check_stop_on_final_page(true);
}

#[test]
fn sc_035_handover_lookup_interrupted_before_start_returns_unused_reservation() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  prepare(&mut world, 9);
  seed_existing_worktree_order(&world);
  fs::write(world.dir.path().join("marked"), "").unwrap();
  stop_during_lookup(&mut world, 59);
  let stopped = delivery(&world, ALPHA);
  assert_eq!((stopped.status.as_str(), stopped.attempts, stopped.dispatch.as_deref()), ("failed_retry", 9, None));
  assert_eq!(calls(world.dir.path()), "list\n");
  reboot(world.dir.path(), stopped.due.unwrap());
  let done = delivery(&world, ALPHA);
  assert_eq!((done.status.as_str(), done.attempts, done.dispatch.as_deref()), ("delivered", 10, Some("ctx_clock")));
  assert_eq!(calls(world.dir.path()), "list\nlist\nworkers\nrecord\n");
}

#[test]
fn sc_035_stop_on_the_successful_final_page_returns_only_the_unused_reservation() {
  check_stop_on_final_page(false);
}

fn check_stop_on_final_page(existing_worktree: bool) {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  prepare(&mut world, 9);
  if existing_worktree {
    seed_existing_worktree_order(&world);
  }
  let root = world.dir.path();
  fs::write(root.join("marked"), "").unwrap();
  fs::write(root.join("gate-down"), "").unwrap();
  stop_during_lookup(&mut world, 60);
  let root = world.dir.path();
  let stopped = delivery(&world, ALPHA);
  reboot(root, stopped.due.unwrap());
  let retry = delivery(&world, ALPHA);
  fs::remove_file(root.join("gate-down")).unwrap();
  reboot(root, retry.due.unwrap());
  let done = delivery(&world, ALPHA);
  reboot(root, world.now + 1000);
  let trace = calls(root);
  eprintln!("stopped={stopped:?}\nretry={retry:?}\nfinal={done:?} calls={trace:?}");
  assert_eq!(trace, "list\nworkers\nrecord-failed\nrecord-failed\nrecord\n");
  assert!(!root.join("starts").exists());
  assert_eq!(delivery(&world, ALPHA), done);
  assert!(stopped.tree.is_some());
  for row in [&stopped, &retry, &done] {
    assert_eq!((&row.key, &row.tree), (&stopped.key, &stopped.tree));
    assert_eq!(row.dispatch.as_deref(), Some("ctx_clock"));
    assert_eq!(row.attempts, 9);
  }
  for row in [&stopped, &retry] {
    assert_eq!((row.status.as_str(), row.error.as_deref()), ("failed_retry", Some("GateRecordPendingLocated")));
  }
  assert_eq!(done.status, "delivered");
}

fn stop_during_lookup(world: &mut World, stop_at: u64) {
  let config = world.config_path();
  let mut core = StartupOutcome::boot(&config, &env(), healthy_budget()).unwrap();
  let driver = SyncDriver::new(config, env());
  let mut orca = clocked_orca(world.dir.path());
  let mut ports = PortBundle {
    github: &mut world.github,
    orca: &mut orca,
    git: &mut world.git,
    host: &mut world.host,
    notifier: &mut world.notifier,
  };
  let report = driver.drive_until(
    &mut core,
    &mut ports,
    RuntimeEnvelope { now: TimestampSecs::new(world.now), input: RuntimeInput::Restarted },
    &mut || fs::read_to_string(world.dir.path().join("clock")).unwrap().trim().parse::<u64>().unwrap() >= stop_at,
  );
  assert!(report.interrupted && report.fatal.is_none());
}

#[test]
fn sc_035_recording_an_existing_worker_at_stop_keeps_the_nine_used_attempts() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  prepare(&mut world, 9);
  fs::write(world.dir.path().join("marked"), "").unwrap();
  stop_during_lookup(&mut world, 60);
  let done = delivery(&world, ALPHA);
  assert_eq!((done.status.as_str(), done.attempts, done.dispatch.as_deref()), ("delivered", 9, Some("ctx_clock")));
  assert!(done.tree.is_some());
  reboot(world.dir.path(), world.now + 1000);
  assert_eq!(delivery(&world, ALPHA), done);
  assert_eq!(calls(world.dir.path()), "list\nworkers\nrecord\n");
}

#[test]
fn sc_035_stop_after_sending_the_start_keeps_the_tenth_attempt() {
  let mut world = World::start(&[RepoSpec::claude(ALPHA, 1)], true);
  seed_retry(&mut world, ALPHA, 77);
  prepare(&mut world, 9);
  fs::write(world.dir.path().join("lose"), "").unwrap();
  fs::write(world.dir.path().join("gate-down"), "").unwrap();
  // 59秒ずつの起動前照合、起動、再照合に続き、最後の worker-list が 1 秒で返る。
  stop_during_lookup(&mut world, 178);
  let stopped = delivery(&world, ALPHA);
  assert_eq!(
    (stopped.attempts, stopped.dispatch.as_deref(), stopped.error.as_deref()),
    (10, Some("ctx_clock"), Some("GateRecordPendingLocated"))
  );
  fs::remove_file(world.dir.path().join("gate-down")).unwrap();
  reboot(world.dir.path(), stopped.due.unwrap());
  let done = delivery(&world, ALPHA);
  assert_eq!((done.status.as_str(), done.attempts), ("delivered", 10));
  assert_eq!(calls(world.dir.path()), "list\nstart\nlist\nworkers\nrecord-failed\nrecord\n");
}
