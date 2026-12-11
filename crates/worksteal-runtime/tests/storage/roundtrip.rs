//! `hydrate(load(save(s))) == s`：公開遷移の無作為列で作った状態を、毎ステップ永続化して読み戻す。

use proptest::prelude::*;
use worksteal_domain::{
  CompositeHeartbeatSignal, DurationSecs, EjectionReason, ExternalEscalationCause, GitHubObservation, HeartbeatPolicy,
  IssueNumber, MaxWorkers, ObservationSource, ObservedGitHubState, OrcaWorkerStatus, PrNumber, PriorityTier,
  RestrictedAction, RetryLimit, RetryPolicy, TaskKey, TaskState, TimestampSecs, WorkerSlotState,
};
use worksteal_runtime::{
  FencedReport, GatewayCommand, ObservationCommand, PoolCommand, TaskCommand, TickCommand, WorkerCommand,
};

use crate::support::{Fixture, add_pool, budget, register, repo, state_of, worker};

const REPOS: [&str; 3] = ["acme/alpha", "acme/beta", "other/gamma"];
const WORKERS: [&str; 6] = ["w-1", "w-2", "w-3", "w-4", "w-5", "w-6"];

/// 試験用の決定的な疑似乱数列（線形合同法）。
struct Lcg(u64);

impl Lcg {
  fn next(&mut self, bound: u64) -> u64 {
    self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (self.0 >> 33) % bound
  }

  fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
    items[self.next(items.len() as u64) as usize]
  }

  fn issues(&mut self, max_len: u64) -> Vec<IssueNumber> {
    let len = self.next(max_len + 1);
    (0..len).map(|_| IssueNumber::new(1 + self.next(8)).expect("issue")).collect()
  }

  fn pr(&mut self) -> PrNumber {
    PrNumber::new(1 + self.next(4)).expect("pr")
  }

  fn task(&mut self, issued: u64) -> TaskKey {
    TaskKey::new(0, 1 + self.next(issued.max(1)))
  }
}

/// 遷移の検証中に到達した状態の記録（空振りでないことの確認）。
#[derive(Default)]
struct Coverage {
  task_states: Vec<TaskState>,
  draining: bool,
  faulted: bool,
  local_deque: bool,
  multi_pool: bool,
  global_paused: bool,
  readded: bool,
  leased: bool,
  effect_types: Vec<String>,
}

fn retry_policy() -> RetryPolicy {
  RetryPolicy::new(RetryLimit::new(2).expect("limit"), vec![DurationSecs::new(30)]).expect("retry policy")
}

fn observation(rng: &mut Lcg, issued: u64, now: u64) -> GitHubObservation {
  let task_key = if rng.next(2) == 0 { Some(rng.task(issued)) } else { None };
  GitHubObservation {
    source: ObservationSource::Webhook,
    task_key,
    linked_issues: rng.issues(3),
    parent_issue: None,
    base_priority: None,
    blocked_by_issues: rng.issues(2),
    closed_issues: rng.issues(3),
    pr_number: if rng.next(2) == 0 { Some(rng.pr()) } else { None },
    fetch_started_at: TimestampSecs::new(now),
    github_updated_at: TimestampSecs::new(now),
    delivery_id_hash: None,
    observed_state: match rng.next(4) {
      | 0 => ObservedGitHubState::Open,
      | 1 => ObservedGitHubState::InMergeQueue,
      | 2 => ObservedGitHubState::Merged,
      | _ => ObservedGitHubState::Ejected(EjectionReason::CiFailed),
    },
  }
}

fn pool_command(rng: &mut Lcg) -> GatewayCommand {
  let r = repo(rng.pick(&REPOS));
  let command = match rng.next(9) {
    | 0 | 1 => PoolCommand::Add { repo: r, max_workers: MaxWorkers::new(1 + rng.next(3) as u16).expect("mw") },
    | 2 => PoolCommand::Remove { repo: r },
    | 3 => PoolCommand::Pause { repo: r },
    | 4 => PoolCommand::Resume { repo: r },
    | 5 => PoolCommand::SetPaused { repo: r, paused: rng.next(2) == 0 },
    | 6 => PoolCommand::ReloadMaxWorkers { repo: r, max_workers: MaxWorkers::new(1 + rng.next(3) as u16).expect("mw") },
    | 7 => PoolCommand::SetGlobalPaused { paused: rng.next(3) == 0 },
    | _ => PoolCommand::SetHostBudget { budget: budget(rng.next(4) != 0) },
  };
  GatewayCommand::Pool(command)
}

fn task_command(rng: &mut Lcg, issued: &mut u64) -> TaskCommand {
  let task = rng.task(*issued);
  match rng.next(11) {
    | 0 | 1 => {
      *issued += 1;
      TaskCommand::Enqueue {
        key: TaskKey::new(0, *issued),
        linked_issues: rng.issues(3),
        parent_issue: None,
        blocked_by_issues: rng.issues(2),
        priority: if rng.next(2) == 0 { PriorityTier::Normal } else { PriorityTier::BugFirst },
      }
    },
    | 2 => TaskCommand::LinkPr { task, pr: rng.pr() },
    | 3 => TaskCommand::Exclude { task, by_label: rng.next(2) == 0 },
    | 4 => TaskCommand::Unexclude { task, by_label: rng.next(2) == 0 },
    | 5 => TaskCommand::Reprioritize { task, priority: PriorityTier::MergeQueueRecovery },
    | 6 => TaskCommand::RecoverEscalated { task },
    | 7 => TaskCommand::Escalate {
      task,
      cause: if rng.next(2) == 0 {
        ExternalEscalationCause::UnpushedDiffUnsafe
      } else {
        ExternalEscalationCause::RestrictedAction(RestrictedAction::ForcePush)
      },
    },
    | 8 => TaskCommand::CompleteEscalated { task },
    | 9 => TaskCommand::EnqueueLocal { worker: worker(rng.pick(&WORKERS)), task },
    | _ => {
      if rng.next(2) == 0 {
        TaskCommand::CompleteAwaitingManually { task }
      } else {
        TaskCommand::VerifyMergedIssueClosures { task, closed_issues: rng.issues(3), grace: DurationSecs::new(60) }
      }
    },
  }
}

fn signal(rng: &mut Lcg) -> CompositeHeartbeatSignal {
  CompositeHeartbeatSignal {
    orca_status: match rng.next(5) {
      | 0 => OrcaWorkerStatus::Working,
      | 1 => OrcaWorkerStatus::Idle,
      | 2 => OrcaWorkerStatus::Completed,
      | 3 => OrcaWorkerStatus::Errored,
      | _ => OrcaWorkerStatus::QuotaPaused,
    },
    has_worktree_process: rng.next(2) == 0,
    has_heavy_queue_job: rng.next(2) == 0,
  }
}

/// 現在どこかのプールにある有効リースを 1 つ選ぶ（フェンシング報告の対象）。
fn leased_task(fixture: &Fixture, rng: &mut Lcg) -> Option<(&'static str, TaskKey, worksteal_domain::FencingEpoch)> {
  let name = rng.pick(&REPOS);
  let key = fixture.gateway.interns().repo_key(&repo(name))?;
  let pool = fixture.gateway.scheduler().pools.iter().find(|p| p.repo_key == key)?;
  let task = pool.tasks.iter().find(|t| t.active_lease.is_some())?;
  Some((name, task.key, task.active_lease?.epoch))
}

fn random_command(fixture: &Fixture, rng: &mut Lcg, issued: &mut u64, now: u64) -> GatewayCommand {
  let name = rng.pick(&REPOS);
  match rng.next(12) {
    | 0 => pool_command(rng),
    | 1 => register(name, rng.pick(&WORKERS)),
    | 2 | 3 => GatewayCommand::Task { repo: repo(name), command: task_command(rng, issued) },
    | 4 | 5 => {
      let command = match rng.next(3) {
        | 0 => TickCommand::ScheduleNext { worker: worker(rng.pick(&WORKERS)) },
        | 1 => TickCommand::Steal { worker: worker(rng.pick(&WORKERS)) },
        | _ => TickCommand::ScheduleAndSteal,
      };
      GatewayCommand::Tick { repo: repo(name), command }
    },
    | 6 => {
      let command = if rng.next(2) == 0 {
        TickCommand::TickCooldown
      } else {
        TickCommand::PromoteStalePrs { threshold: DurationSecs::new(300) }
      };
      GatewayCommand::Tick { repo: repo(name), command }
    },
    | 7 => {
      let command = if rng.next(4) == 0 {
        WorkerCommand::RecoverFaulted { worker: worker(rng.pick(&WORKERS)) }
      } else {
        WorkerCommand::EvaluateHeartbeat {
          worker: worker(rng.pick(&WORKERS)),
          signal: signal(rng),
          heartbeat_policy: HeartbeatPolicy::default_policy(),
          retry_policy: retry_policy(),
        }
      };
      GatewayCommand::Worker { repo: repo(name), command }
    },
    | 8 => match leased_task(fixture, rng) {
      | Some((leased_repo, task, epoch)) => {
        let report = if rng.next(2) == 0 {
          FencedReport::Complete { task, epoch, closed_issues: rng.issues(3) }
        } else {
          FencedReport::UpdateStatus { task, epoch }
        };
        GatewayCommand::Fenced { repo: repo(leased_repo), report }
      },
      | None => GatewayCommand::Tick { repo: repo(name), command: TickCommand::ScheduleAndSteal },
    },
    | 9 => {
      let pr = rng.pr();
      let command = match rng.next(3) {
        | 0 => ObservationCommand::MergeQueueEntered { pr },
        | 1 => ObservationCommand::MergeQueueMerged { pr, closed_issues: rng.issues(3) },
        | _ => ObservationCommand::MergeQueueEjected {
          pr,
          reason: EjectionReason::MergeConflict,
          retry_policy: retry_policy(),
        },
      };
      GatewayCommand::Observation { repo: repo(name), command }
    },
    | _ => {
      *issued += 1;
      GatewayCommand::Observation {
        repo: repo(name),
        command: ObservationCommand::Apply {
          new_task_key: TaskKey::new(0, *issued),
          observation: observation(rng, *issued, now),
          retry_policy: retry_policy(),
          grace: DurationSecs::new(60),
        },
      }
    },
  }
}

fn record(fixture: &Fixture, coverage: &mut Coverage, removed: &mut Vec<String>, command: &GatewayCommand) {
  let scheduler = fixture.gateway.scheduler();
  for pool in &scheduler.pools {
    for task in &pool.tasks {
      if !coverage.task_states.contains(&task.state) {
        coverage.task_states.push(task.state);
      }
      coverage.leased |= task.active_lease.is_some();
    }
    for slot in &pool.slots {
      coverage.draining |= slot.state == WorkerSlotState::Draining && slot.current_task.is_some();
      coverage.faulted |= slot.state == WorkerSlotState::Faulted;
      coverage.local_deque |= !slot.local_deque.entries.is_empty();
    }
  }
  coverage.multi_pool |= scheduler.pools.len() >= 2;
  coverage.global_paused |= scheduler.global_paused;
  match command {
    | GatewayCommand::Pool(PoolCommand::Remove { repo }) => removed.push(repo.to_string()),
    | GatewayCommand::Pool(PoolCommand::Add { repo, .. }) => coverage.readded |= removed.contains(&repo.to_string()),
    | _ => {},
  }
}

/// 3 プール・6 ワーカーで初期化し、無作為な公開遷移を流す。各ステップの後で DB から復元した状態が
/// メモリの状態と一致することを確かめる。
fn run_walk(seed: u64, steps: usize, coverage: &mut Coverage) {
  let mut fixture = Fixture::new();
  let mut rng = Lcg(seed);
  for (i, name) in REPOS.iter().enumerate() {
    assert!(fixture.apply(add_pool(name, 3), 1_000));
    assert!(fixture.apply(register(name, WORKERS[2 * i]), 1_000));
    assert!(fixture.apply(register(name, WORKERS[2 * i + 1]), 1_000));
  }
  let (mut issued, mut now, mut removed) = (0_u64, 1_000_u64, Vec::new());
  for step in 0..steps {
    now += rng.next(400);
    let command = random_command(&fixture, &mut rng, &mut issued, now);
    if fixture.apply(command.clone(), now) {
      record(&fixture, coverage, &mut removed, &command);
    }
    let reloaded = fixture.reloaded();
    assert_eq!(reloaded, fixture.gateway, "seed {seed} step {step}: hydrate(load(save(s))) != s after {command:?}");
  }
  assert_eq!(
    state_of(&fixture.reopened()),
    state_of(&fixture.gateway),
    "seed {seed}: state differs after reopening the database"
  );
  let db = fixture.raw();
  let mut statement = db.prepare("SELECT DISTINCT effect_type FROM outbox_entries").expect("outbox query");
  for effect_type in statement.query_map([], |row| row.get::<_, String>(0)).expect("outbox rows") {
    let effect_type = effect_type.expect("effect type");
    if !coverage.effect_types.contains(&effect_type) {
      coverage.effect_types.push(effect_type);
    }
  }
}

// ブループリント §5.3 と同じ 300 系列 × 120 歩。debug ビルドの実測で storage 結合試験全体が約 25 秒（2026-12-11）。
proptest! {
  #![proptest_config(ProptestConfig::with_cases(300))]

  #[test]
  fn load_after_save_reproduces_state_reached_by_public_transitions(seed in any::<u64>()) {
    run_walk(seed, 120, &mut Coverage::default());
  }
}

/// 固定シードで同じ歩みを流し、すべての状態に到達したこと（性質が空振りしていないこと）を確かめる。
#[test]
fn round_trip_walk_reaches_every_state_shape() {
  let mut coverage = Coverage::default();
  for seed in 0..40 {
    run_walk(seed, 150, &mut coverage);
  }
  for state in [
    TaskState::Blocked,
    TaskState::Queued,
    TaskState::Assigned,
    TaskState::InMergeQueue,
    TaskState::AwaitingIssueClose,
    TaskState::Cooldown,
    TaskState::Completed,
    TaskState::Escalated,
  ] {
    assert!(coverage.task_states.contains(&state), "random walk never reached {state:?}");
  }
  assert!(coverage.leased, "no lease");
  assert!(coverage.draining, "no draining slot with a task");
  assert!(coverage.faulted, "no faulted slot");
  assert!(coverage.local_deque, "no non-empty local deque");
  assert!(coverage.multi_pool, "never more than one pool");
  assert!(coverage.global_paused, "never globally paused");
  assert!(coverage.readded, "never re-added a removed pool");
  for effect_type in ["SpawnWorker", "ResumeWorker", "InterruptWorker", "NotifyLieutenant"] {
    assert!(coverage.effect_types.iter().any(|t| t == effect_type), "outbox never stored {effect_type}");
  }
}
