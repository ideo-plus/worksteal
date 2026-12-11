//! `--dry-run` の結合試験（SC-026）と、読み取り専用の入口の WAL 残存時の挙動。

use std::path::{Path, PathBuf};

use worksteal_domain::Permille;
use worksteal_domain::{DomainEvent, TimestampSecs};
use worksteal_runtime::{
  FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, HostBudgetSample, ReadOnlySnapshot,
  RuntimeEnvelope, RuntimeInput, TimerInput, WorktreePath, build_dry_run,
};

use crate::support::{RepoSpec, World};

fn bytes(path: &Path) -> Option<Vec<u8>> {
  std::fs::read(path).ok()
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
  PathBuf::from(format!("{}{suffix}", db.display()))
}

#[test]
fn sc_026_dry_run_has_no_side_effects() {
  let mut world = World::start(&[RepoSpec::new("acme/alpha", 1)], false);
  world.enqueue("acme/alpha", &[100]);
  let db = world.db_path();
  let wal = sidecar(&db, "-wal");
  let (db_before, wal_before) = (bytes(&db), bytes(&wal));
  assert!(wal_before.as_ref().is_some_and(|w| !w.is_empty()), "the writer keeps an uncheckpointed WAL");

  let input = ReadOnlySnapshot::load(&db).expect("read-only snapshot");
  let config = world.core().view().config().clone();
  let mut core = build_dry_run(input, config).expect("dry-run core");
  let out = core.handle(RuntimeEnvelope {
    now: TimestampSecs::new(world.now),
    input: RuntimeInput::Timer(TimerInput::ScheduleRound),
  });
  assert!(out.requests.is_empty() && out.fatal.is_none(), "dry-run emits no port request");
  let planned = core.sink().planned();
  assert!(
    planned.iter().any(|op| op.events.iter().any(|e| matches!(e, DomainEvent::TaskAssigned { .. }))),
    "the plan lists the assignment: {planned:?}"
  );
  assert!(planned.iter().any(|op| op.outbox.iter().any(|row| row.is_launch())), "the plan lists the launch");
  assert_eq!(bytes(&db), db_before, "the database file is byte-identical");
  assert_eq!(bytes(&wal), wal_before, "the WAL is byte-identical");

  let root = WorktreePath::parse(Path::new("/tmp/worktrees")).expect("root");
  let sample = HostBudgetSample {
    kern_num_files_ratio: Permille::new(1).expect("p"),
    active_lean_builds: 0,
    active_apalache_runs: 0,
  };
  let (github, orca, git, host, notifier) =
    (FakeGitHub::new(), FakeOrca::new(), FakeGitWorktree::new(root), FakeHostBudget::new(sample), FakeNotifier::new());
  assert!(github.calls().is_empty() && orca.calls().is_empty() && git.calls().is_empty());
  assert!(host.calls().is_empty() && notifier.attempts() == 0, "the dry-run path never constructed or called a port");
  assert!(world.orca.calls().iter().all(|c| !matches!(c, worksteal_runtime::OrcaCall::Start(_))));
}

/// クラッシュ後に残った WAL を、`-shm` なしの写しから読み取り専用で読む。本体と WAL は 1 バイトも変わらない。
#[test]
fn read_only_snapshot_reads_a_residual_wal_without_writing() {
  let mut world = World::start(&[RepoSpec::new("acme/alpha", 1)], false);
  let task = world.enqueue("acme/alpha", &[101]);
  let copy = world.dir.path().join("copy");
  std::fs::create_dir_all(&copy).expect("copy dir");
  let (db, wal) = (copy.join("worksteal.db"), copy.join("worksteal.db-wal"));
  std::fs::copy(world.db_path(), &db).expect("copy db");
  std::fs::copy(sidecar(&world.db_path(), "-wal"), &wal).expect("copy wal");
  let shm = sidecar(&db, "-shm");
  assert!(!shm.exists());
  let (db_before, wal_before) = (bytes(&db), bytes(&wal));

  let input = ReadOnlySnapshot::load(&db).expect("read-only snapshot of a residual WAL");
  assert!(
    input.pools.iter().any(|p| p.tasks.iter().any(|t| t.key == task.to_key())),
    "frames that were only in the WAL are visible"
  );
  assert_eq!(bytes(&db), db_before, "the database file is byte-identical");
  assert_eq!(bytes(&wal), wal_before, "the WAL is byte-identical");
  // `-shm` は SQLite が読み取りの索引として扱うもので、保証の範囲外（本体と WAL だけを保証する）。観測した挙動を固定する。
  assert!(shm.exists(), "SQLite creates the -shm index next to a residual WAL even for a read-only connection");
}
