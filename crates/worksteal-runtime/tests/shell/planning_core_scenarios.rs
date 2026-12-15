//! 計画の核（dry-run・観測モード）：観測は取り込み、割当の判定（割当・スティール・引き継ぎと付随するエスカレーション）
//! は計画として出すだけで取り込まない（REQ-WS-002・REQ-WS-038）。DB が無ければ空の初期状態から始める（SC-047）。

use std::path::Path;

use proptest::prelude::*;
use worksteal_domain::{IssueNumber, RequestedAction, RestrictedAction, TaskState, TimestampSecs};
use worksteal_runtime::{
  ControlInput, DryRunSink, HydrationInput, IssueSnapshot, ObservationInput, PlannedOperation, ReadOnlySnapshot,
  RepoSnapshot, RuntimeCore, RuntimeEnvelope, RuntimeInput, ShellRecords, SqliteStore, StoreError, TaskControl,
  TimerInput, ValidatedConfig, build_dry_run,
};

use crate::support::{RepoSpec, World, config_yaml, env, repo};

const OPEN: &str = "acme/beta";

fn planning_core(world: &World) -> RuntimeCore<DryRunSink> {
  let (input, shell) = ReadOnlySnapshot::load(&world.db_path()).expect("read-only snapshot");
  build_dry_run(input, shell, world.core().view().config().clone()).expect("planning core")
}

fn step(core: &mut RuntimeCore<DryRunSink>, now: u64, input: RuntimeInput) -> Vec<PlannedOperation> {
  let out = core.handle(RuntimeEnvelope { now: TimestampSecs::new(now), input });
  assert!(out.fatal.is_none(), "{:?}", out.fatal);
  assert!(out.requests.is_empty(), "a planning core never asks a port: {:?}", out.requests);
  core.drain_planned()
}

fn assigned_events(planned: &[PlannedOperation]) -> usize {
  planned
    .iter()
    .flat_map(|op| op.events.iter())
    .filter(|event| matches!(event, worksteal_domain::DomainEvent::TaskAssigned { .. }))
    .count()
}

fn states(core: &RuntimeCore<DryRunSink>) -> Vec<(TaskState, bool)> {
  let view = core.view();
  view
    .scheduler()
    .pools
    .iter()
    .flat_map(|pool| pool.tasks.iter())
    .map(|t| (t.state, t.active_lease.is_some()))
    .collect()
}

#[test]
fn a_planning_core_plans_one_assignment_per_repository_and_round_without_applying_it() {
  let mut world = World::start(&[RepoSpec::new(OPEN, 2)], false);
  world.enqueue(OPEN, &[300]);
  world.enqueue(OPEN, &[301]);
  let mut core = planning_core(&world);
  let epoch = core.view().scheduler().next_epoch;
  for round in 0..2 {
    let planned = step(&mut core, world.now, RuntimeInput::Timer(TimerInput::ScheduleRound));
    assert_eq!(assigned_events(&planned), 1, "round {round} plans the first assignment only: {planned:?}");
    assert_eq!(states(&core), vec![(TaskState::Queued, false); 2], "round {round} applies nothing");
    assert_eq!(core.view().scheduler().next_epoch, epoch, "no epoch is issued");
  }
}

#[test]
fn a_planning_core_plans_the_escalation_of_a_prior_assignment_without_a_worktree() {
  let mut world = World::start(&[RepoSpec::new(OPEN, 1)], false);
  let prior = world.enqueue(OPEN, &[200]);
  world.timer(TimerInput::ScheduleRound);
  let action = RequestedAction::Restricted(RestrictedAction::ForcePush);
  world.control(ControlInput::Task(TaskControl::RequestRestricted { repo: repo(OPEN), task: prior.clone(), action }));
  world.control(ControlInput::Task(TaskControl::RecoverEscalated { repo: repo(OPEN), task: prior.clone() }));
  assert_eq!(world.state(OPEN, &prior), TaskState::Queued);
  let cleared = world
    .raw()
    .execute("UPDATE worker_dispatches SET worktree_path = NULL WHERE task_key = ?1", [prior.as_str()])
    .expect("clear the prior worktree");
  assert!(cleared > 0, "the prior dispatch exists");

  let mut core = planning_core(&world);
  let planned = step(&mut core, world.now, RuntimeInput::Timer(TimerInput::ScheduleRound));
  let escalation = planned.iter().flat_map(|op| op.audits.iter()).find(|a| a.event_type == "WorktreeHandoverEscalated");
  assert!(escalation.is_some(), "the escalation is planned: {planned:?}");
  assert!(
    planned
      .iter()
      .flat_map(|op| op.events.iter())
      .any(|event| matches!(event, worksteal_domain::DomainEvent::TaskStateChanged { to: TaskState::Escalated, .. })),
    "the plan carries the transition: {planned:?}"
  );
  assert_eq!(states(&core), vec![(TaskState::Queued, false)], "the task stays queued in memory");
  assert!(core.view().outbox().is_empty(), "no notice row is kept in memory");
}

#[test]
fn an_absent_database_is_read_as_the_state_a_fresh_database_holds() {
  let dir = tempfile::tempdir().expect("tempdir");
  let db = dir.path().join("fresh.db");
  assert!(ReadOnlySnapshot::load_if_present(&db).expect("absent").is_none());
  assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0, "nothing is created");

  let empty = HydrationInput::empty().expect("empty state");
  let store = SqliteStore::open(&db, 5_000).expect("fresh store");
  let fresh = store.load().expect("load fresh");
  assert_eq!(
    (empty.next_epoch, empty.global_paused, empty.commit_seq, empty.pools),
    (fresh.next_epoch, fresh.global_paused, fresh.commit_seq, fresh.pools)
  );
}

#[test]
fn only_a_missing_main_file_without_a_wal_counts_as_absent() {
  let dir = tempfile::tempdir().expect("tempdir");
  let db = dir.path().join("w.db");
  std::fs::write(dir.path().join("w.db-wal"), b"").expect("empty wal");
  std::fs::write(dir.path().join("w.db-shm"), b"").expect("empty shm");
  assert!(ReadOnlySnapshot::load_if_present(&db).expect("empty sidecars are ignored").is_none());

  std::fs::write(dir.path().join("w.db-wal"), b"frames").expect("wal");
  assert!(matches!(ReadOnlySnapshot::load_if_present(&db), Err(StoreError::IncompleteWal)));

  let link = dir.path().join("link.db");
  std::os::unix::fs::symlink(dir.path().join("nowhere.db"), &link).expect("dangling link");
  assert!(ReadOnlySnapshot::load_if_present(&link).is_err(), "a dangling symlink is not an absent database");

  let zero = dir.path().join("zero.db");
  std::fs::write(&zero, b"").expect("zero bytes");
  assert!(ReadOnlySnapshot::load_if_present(&zero).is_err(), "an empty main file is not an absent database");
  let garbage = dir.path().join("garbage.db");
  std::fs::write(&garbage, b"not a database at all, just bytes").expect("garbage");
  assert!(ReadOnlySnapshot::load_if_present(&garbage).is_err());
}

fn empty_core(dir: &Path) -> RuntimeCore<DryRunSink> {
  let yaml = config_yaml(&dir.join("absent.db"), &[RepoSpec::new(OPEN, 2)], false);
  let config = ValidatedConfig::from_yaml(yaml.as_bytes(), &env()).expect("config");
  build_dry_run(HydrationInput::empty().expect("empty"), ShellRecords::default(), config).expect("core")
}

fn snapshot(issues: &[u64], now: u64) -> RepoSnapshot {
  RepoSnapshot {
    repo: repo(OPEN),
    fetch_started_at: TimestampSecs::new(now),
    issues: issues
      .iter()
      .map(|n| IssueSnapshot {
        number: IssueNumber::new(*n).expect("issue"),
        closed: false,
        is_bug: n % 2 == 0,
        excluded_by_label: false,
        parent: None,
        blocked_by: Vec::new(),
        updated_at: TimestampSecs::new(now),
      })
      .collect(),
    pull_requests: Vec::new(),
  }
}

#[derive(Debug, Clone)]
enum Event {
  Observe(Vec<u64>),
  Timer(TimerInput),
}

fn event() -> impl Strategy<Value = Event> {
  prop_oneof![
    prop::collection::btree_set(1_u64..40, 0..6).prop_map(|issues| Event::Observe(issues.into_iter().collect())),
    prop_oneof![
      Just(TimerInput::ScheduleRound),
      Just(TimerInput::CooldownSweep),
      Just(TimerInput::StalePrSweep),
      Just(TimerInput::OutboxDue),
      Just(TimerInput::IssueCloseSweep),
    ]
    .prop_map(Event::Timer),
  ]
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(64))]

  /// REQ-WS-038 の性質：空の状態から始めた計画の核は、任意の観測とタイマーの列に対して `epoch` を発行せず、
  /// どのタスクも `Assigned` にせず、リースも持たない。観測した Issue はタスクとして取り込む。
  #[test]
  fn sc_048_any_observation_sequence_issues_no_epoch_and_assigns_nothing(events in prop::collection::vec(event(), 1..12)) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut core = empty_core(dir.path());
    step(&mut core, 1_000, RuntimeInput::Restarted);
    let epoch = core.view().scheduler().next_epoch;
    let mut seen = std::collections::BTreeSet::new();
    for (i, event) in events.into_iter().enumerate() {
      let now = 1_001 + u64::try_from(i).expect("index");
      let input = match event {
        | Event::Observe(issues) => {
          seen.extend(issues.iter().copied());
          RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snapshot(&issues, now)))
        },
        | Event::Timer(timer) => RuntimeInput::Timer(timer),
      };
      step(&mut core, now, input);
      prop_assert_eq!(core.view().scheduler().next_epoch, epoch);
      prop_assert!(states(&core).iter().all(|(state, leased)| *state != TaskState::Assigned && !leased));
    }
    prop_assert!(states(&core).len() <= seen.len());
    prop_assert_eq!(states(&core).is_empty(), seen.is_empty(), "observed issues are ingested as tasks");
  }
}
