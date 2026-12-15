//! `--dry-run` の結合試験（SC-026）と、読み取り専用の入口の WAL 残存時の挙動。

use std::path::{Path, PathBuf};

use worksteal_domain::{RequestedAction, RestrictedAction, TaskState, TimestampSecs};
use worksteal_runtime::{
  ControlInput, OutboxPayload, ReadOnlySnapshot, RuntimeEnvelope, RuntimeInput, TaskControl, TimerInput, build_dry_run,
};

use crate::support::{RepoSpec, World, repo};

const GATED: &str = "acme/alpha";
const OPEN: &str = "acme/beta";

fn bytes(path: &Path) -> Option<Vec<u8>> {
  std::fs::read(path).ok()
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
  PathBuf::from(format!("{}{suffix}", db.display()))
}

/// SC-026：ゲート対象のプールと前の担当があるタスクを持つ DB で dry-run の巡回を 1 回流す。要求は 1 つも出さず
/// （`EMITS_REQUESTS == false` の分岐で、ゲートは許可された場合の割当を、D3 は検査の要求とスティールを計画に出す）、
/// DB と WAL は 1 バイトも変わらない。
#[test]
fn sc_026_dry_run_has_no_side_effects() {
  let mut world = World::start(&[RepoSpec::claude(GATED, 1), RepoSpec::new(OPEN, 1)], true);
  let prior = world.enqueue(OPEN, &[200]);
  world.timer(TimerInput::ScheduleRound);
  assert!(world.lease_epoch(OPEN, &prior).is_some(), "the open pool assigned the task once");
  let action = RequestedAction::Restricted(RestrictedAction::ForcePush);
  world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(OPEN), task: prior.clone(), action }));
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(OPEN), task: prior.clone() }));
  assert_eq!(world.state(OPEN, &prior), TaskState::Queued, "the task is queued again with a prior assignment");
  let fresh = world.enqueue(GATED, &[100]);
  let db = world.db_path();
  let wal = sidecar(&db, "-wal");
  let (db_before, wal_before) = (bytes(&db), bytes(&wal));
  assert!(wal_before.as_ref().is_some_and(|w| !w.is_empty()), "the writer keeps an uncheckpointed WAL");
  let calls_before = (world.orca.calls().len(), world.git.calls().len(), world.github.calls().len());

  let (input, shell) = ReadOnlySnapshot::load(&db).expect("read-only snapshot");
  let config = world.core().view().config().clone();
  let mut core = build_dry_run(input, shell, config).expect("dry-run core");
  let out = core.handle(RuntimeEnvelope {
    now: TimestampSecs::new(world.now),
    input: RuntimeInput::Timer(TimerInput::ScheduleRound),
  });
  assert!(out.fatal.is_none(), "{:?}", out.fatal);
  assert!(out.requests.is_empty(), "dry-run asks neither the gate nor the inspector: {:?}", out.requests);

  let planned = core.sink().planned();
  let gated_launch =
    planned.iter().filter(|op| op.repo.as_ref() == Some(&repo(GATED))).flat_map(|op| op.outbox.iter()).find_map(
      |row| match &row.payload {
        | OutboxPayload::Launch(order) if order.launch.task == fresh => Some(order.record_start),
        | _ => None,
      },
    );
  assert_eq!(gated_launch, Some(true), "the gated pool plans the launch an allowed gate would start: {planned:?}");
  let inspection = planned
    .iter()
    .flat_map(|op| op.audits.iter())
    .find(|audit| audit.event_type == "WorktreeInspectionRequested" && audit.task.as_ref() == Some(&prior));
  assert!(inspection.is_some(), "the plan shows the reassignment waiting for the D3 inspection: {planned:?}");
  let planned_steal = planned
    .iter()
    .filter(|op| op.repo.as_ref() == Some(&repo(OPEN)))
    .any(|op| op.events.iter().any(|event| matches!(event, worksteal_domain::DomainEvent::TaskAssigned { .. })));
  assert!(planned_steal, "the steal of the task with a prior assignment is planned: {planned:?}");
  let kept = core.view().scheduler().pools.iter().flat_map(|pool| pool.tasks.iter()).find(|t| t.key == prior.to_key());
  assert!(
    kept.is_some_and(|task| task.state == TaskState::Queued && task.active_lease.is_none()),
    "the planned steal is not applied: {kept:?}"
  );

  assert_eq!(bytes(&db), db_before, "the database file is byte-identical");
  assert_eq!(bytes(&wal), wal_before, "the WAL is byte-identical");
  assert_eq!(
    (world.orca.calls().len(), world.git.calls().len(), world.github.calls().len()),
    calls_before,
    "no port was called while planning"
  );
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

  let (input, _) = ReadOnlySnapshot::load(&db).expect("read-only snapshot of a residual WAL");
  assert!(
    input.pools.iter().any(|p| p.tasks.iter().any(|t| t.key == task.to_key())),
    "frames that were only in the WAL are visible"
  );
  assert_eq!(bytes(&db), db_before, "the database file is byte-identical");
  assert_eq!(bytes(&wal), wal_before, "the WAL is byte-identical");
  // `-shm` は SQLite が読み取りの索引として扱うもので、保証の範囲外（本体と WAL だけを保証する）。観測した挙動を固定する。
  assert!(shm.exists(), "SQLite creates the -shm index next to a residual WAL even for a read-only connection");
}
