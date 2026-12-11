//! 段 3e-1 の引き継ぎ（RR37-003・REV31-004・PR #42 CR #14）の結合試験。

use worksteal_domain::{FencingEpoch, ObservedGitHubState, OrcaWorkerStatus, PrNumber, TimestampSecs};
use worksteal_runtime::{
  HeartbeatInput, IssueSnapshot, ObservationInput, OrcaCall, OrcaStatusSample, PullRequestSnapshot, RepoSnapshot,
  RuntimeInput, TimerInput, WorkerLaunch, WorktreeActivity, WorktreeAssignment, WorktreeBase,
};

use crate::support::{RepoSpec, World, issue, repo};

const ALPHA: &str = "acme/alpha";

fn sample(worker: &worksteal_runtime::WorkerId, epoch: FencingEpoch) -> RuntimeInput {
  RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
    repo: repo(ALPHA),
    worker: worker.clone(),
    epoch,
    status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
    activity: WorktreeActivity::default(),
  })
}

/// RR37-003：標本は採った dispatch の世代を持ち、今のリースと世代が違う標本ではリースを失効させない。
#[test]
fn rr37_003_a_sample_of_another_epoch_never_fails_the_current_lease() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  world.timer(TimerInput::ScheduleRound);
  let worker = world.task_worker(ALPHA, &task);
  let current = world.lease_epoch(ALPHA, &task).expect("leased");
  let other = FencingEpoch::new(current.get() + 7).expect("epoch");
  let input = sample(&worker, other);
  world.drive(input);
  assert_eq!(world.lease_epoch(ALPHA, &task), Some(current), "a sample of another epoch is ignored");
  assert_eq!(world.core().view().counters().stale_samples, 1);
  let input = sample(&worker, current);
  world.drive(input);
  assert_eq!(world.lease_epoch(ALPHA, &task), None, "the current epoch's Errored sample fails the lease");
}

fn observe_pr(world: &mut World, head: Option<&str>) {
  let at = TimestampSecs::new(world.now);
  let snapshot = RepoSnapshot {
    repo: repo(ALPHA),
    fetch_started_at: at,
    issues: vec![IssueSnapshot {
      number: issue(5),
      closed: false,
      is_bug: false,
      excluded_by_label: false,
      parent: None,
      blocked_by: Vec::new(),
      updated_at: at,
    }],
    pull_requests: vec![PullRequestSnapshot {
      number: PrNumber::new(40).expect("pr"),
      closing_issues: vec![issue(5)],
      state: ObservedGitHubState::Open,
      updated_at: at,
      head_ref_name: head.map(str::to_string),
    }],
  };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snapshot)));
}

fn last_launch(world: &World) -> WorkerLaunch {
  world
    .orca
    .calls()
    .iter()
    .rev()
    .find_map(|call| match call {
      | OrcaCall::Start(launch) => Some((**launch).clone()),
      | _ => None,
    })
    .expect("a worker was started")
}

/// REV31-004（案 b）：PR が既にあるタスクの子作業ツリーは、観測した head ブランチ（push 済み）から作る。
/// 起動要求には担当の Issue と PR の番号が載る（PR #42 CR #14）。
#[test]
fn rev31_004_child_worktree_starts_from_the_observed_pr_head_branch() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let task = world.enqueue(ALPHA, &[5]);
  observe_pr(&mut world, Some("feature-x"));
  assert_eq!(world.task(ALPHA, &task).pr_number, PrNumber::new(40).ok(), "the PR is linked by observation");
  world.timer(TimerInput::ScheduleRound);
  let prepared: Vec<WorktreeBase> = world
    .git
    .calls()
    .iter()
    .filter_map(|call| match call {
      | worksteal_runtime::GitCall::PrepareChild(plan) => Some(plan.base.clone()),
      | _ => None,
    })
    .collect();
  assert_eq!(prepared, vec![WorktreeBase::PushedBranch("feature-x".to_string())]);
  let launch = last_launch(&world);
  assert_eq!(launch.issues, vec![issue(5)]);
  assert_eq!(launch.pr, PrNumber::new(40).ok());
  assert!(matches!(launch.worktree, WorktreeAssignment::Existing(_)), "Orca receives the prepared worktree");
}

/// head が分からない（フォーク・未取得）ときは既定ブランチへ倒さず、`Pr` のまま Git アダプタに判断させる。
#[test]
fn rev31_004_unknown_head_keeps_the_pr_base_instead_of_the_default_branch() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[5]);
  observe_pr(&mut world, None);
  world.timer(TimerInput::ScheduleRound);
  let bases: Vec<WorktreeBase> = world
    .git
    .calls()
    .iter()
    .filter_map(|call| match call {
      | worksteal_runtime::GitCall::PrepareChild(plan) => Some(plan.base.clone()),
      | _ => None,
    })
    .collect();
  assert_eq!(bases, vec![WorktreeBase::Pr(PrNumber::new(40).expect("pr"))]);
}

fn ignored_webhook(world: &mut World, id: u64) {
  let delivery = worksteal_runtime::WebhookDelivery {
    delivery_id_hash: id,
    received_at: TimestampSecs::new(world.now),
    event: worksteal_runtime::WebhookEvent::Ignored,
  };
  world.drive(RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)));
}

fn dedup_rows(world: &World) -> i64 {
  world.raw().query_row("SELECT count(*) FROM webhook_dedup", [], |row| row.get(0)).expect("count")
}

/// 3c-1 引き継ぎ：`Maintenance` は TTL を過ぎた処理済み記録を DB とメモリから消す（同じ配送 ID は再び処理される）。
/// TTL 内の記録は残り、再起動後も重複として捨てられる。
#[test]
fn maintenance_prunes_expired_webhook_dedup_rows_and_old_audits() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let storage = world.core().view().config().storage().clone();
  let ttl = storage.webhook_dedup_ttl_sec.get().max(u64::from(storage.retention_days) * 86_400);
  ignored_webhook(&mut world, 1);
  world.raw().execute(
    "INSERT INTO audit_events (commit_seq, occurred_at, event_type, summary) VALUES (0, ?1, 'TransitionRejected', '{}'),
     (0, ?1, 'ConfigReloadRejected', '{}')",
    [i64::try_from(world.now).expect("now")],
  ).expect("old audits");
  world.advance(ttl + 1);
  ignored_webhook(&mut world, 2);
  assert_eq!(dedup_rows(&world), 2);
  world.timer(TimerInput::Maintenance);
  assert_eq!(dedup_rows(&world), 1, "only the expired delivery is pruned");
  assert_eq!(world.audit_count("TransitionRejected"), 0, "audits older than retention_days are pruned");
  assert_eq!(world.audit_count("ConfigReloadRejected"), 1, "reload-failure audits keep the notice serial");
  ignored_webhook(&mut world, 1);
  ignored_webhook(&mut world, 2);
  let counters = world.core().view().counters();
  assert_eq!((counters.ignored_webhooks, counters.duplicate_webhooks), (3, 1), "id 1 is processed again, id 2 is not");
  world.boot();
  ignored_webhook(&mut world, 2);
  assert_eq!(world.core().view().counters().duplicate_webhooks, 1, "the kept row still deduplicates after restart");
}

fn metrics(world: &mut World) -> worksteal_runtime::MetricsSnapshot {
  let report = world.control(worksteal_runtime::ControlInput::RenderMetrics);
  match report.replies.as_slice() {
    | [worksteal_runtime::ControlReply::Metrics(snapshot)] => (**snapshot).clone(),
    | other => panic!("{other:?}"),
  }
}

/// 3c-1 引き継ぎ：`RenderMetrics` は核の状態と計数を数値だけの `MetricsSnapshot` で返す。
#[test]
fn render_metrics_reports_workers_queue_steals_and_rejections() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let first = world.enqueue(ALPHA, &[5]);
  world.enqueue(ALPHA, &[6]);
  world.timer(TimerInput::ScheduleRound);
  let snapshot = metrics(&mut world);
  assert_eq!(snapshot.active_workers.get(ALPHA), Some(&1));
  assert_eq!(snapshot.queue_depth.get(&(ALPHA.to_string(), "normal")), Some(&1));
  let worker = world.task_worker(ALPHA, &first);
  let epoch = world.lease_epoch(ALPHA, &first).expect("leased");
  let stale = worksteal_runtime::ReportControl::VerifyEpoch { repo: repo(ALPHA), task: first.clone(), epoch: 0 };
  world.control(worksteal_runtime::ControlInput::Report(stale));
  world.drive(sample(&worker, epoch));
  let snapshot = metrics(&mut world);
  assert_eq!(snapshot.steals.get(&(ALPHA.to_string(), "fast_fail")), Some(&1), "{snapshot:?}");
  assert_eq!(snapshot.stale_epoch_rejections.get(ALPHA), Some(&1));
  assert_eq!(snapshot.outbox_entries.len(), 6, "every outbox status is reported");
  assert!(snapshot.outbox_entries.get("delivered").copied().unwrap_or(0) >= 1);
  let unknown = worksteal_runtime::ReportControl::VerifyEpoch { repo: repo("ghost/repo"), task: first, epoch: 0 };
  world.control(worksteal_runtime::ControlInput::Report(unknown));
  let snapshot = metrics(&mut world);
  assert!(!snapshot.stale_epoch_rejections.contains_key("ghost/repo"), "unconfigured repos never become labels");
}

/// REV46-009：`RepoSnapshotFetched` に現れなくなった PR の head は忘れる（閉じた PR の古い head から作らない）。
#[test]
fn rev46_009_a_pr_missing_from_the_repo_snapshot_forgets_its_head() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  world.enqueue(ALPHA, &[5]);
  observe_pr(&mut world, Some("feature-x"));
  let at = TimestampSecs::new(world.now);
  let without_pr = RepoSnapshot { repo: repo(ALPHA), fetch_started_at: at, issues: vec![], pull_requests: vec![] };
  world.drive(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(without_pr)));
  world.timer(TimerInput::ScheduleRound);
  let bases: Vec<WorktreeBase> = world
    .git
    .calls()
    .iter()
    .filter_map(|call| match call {
      | worksteal_runtime::GitCall::PrepareChild(plan) => Some(plan.base.clone()),
      | _ => None,
    })
    .collect();
  assert_eq!(bases, vec![WorktreeBase::Pr(PrNumber::new(40).expect("pr"))], "the stale head is not reused");
}

/// REV46-010：`worksteal_queue_depth` は設定済みのリポジトリの 4 つの `tier` を 0 件でも出す。
#[test]
fn rev46_010_queue_depth_reports_every_tier_even_when_empty() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let snapshot = metrics(&mut world);
  for tier in ["merge_queue_recovery", "stale_pr_recovery", "bug_first", "normal"] {
    assert_eq!(snapshot.queue_depth.get(&(ALPHA.to_string(), tier)), Some(&0), "{tier}");
  }
}

/// REV46-011：`/metrics` のために確定済みの Outbox の行数を読めなくても、核は止まらない（応答を返さず、
/// 受信口が 503 にする）。読めるようになれば数値が戻る。
#[test]
fn rev46_011_an_unreadable_outbox_count_does_not_stop_the_core() {
  let mut world = World::start(&[RepoSpec::new(ALPHA, 1)], false);
  let raw = world.raw();
  raw.execute_batch("ALTER TABLE outbox_entries RENAME TO outbox_entries_hidden").expect("hide");
  let report = world.control(worksteal_runtime::ControlInput::RenderMetrics);
  assert!(report.fatal.is_none(), "a scrape never stops the daemon: {:?}", report.fatal);
  assert!(report.replies.is_empty(), "no snapshot is answered: {:?}", report.replies);
  raw.execute_batch("ALTER TABLE outbox_entries_hidden RENAME TO outbox_entries").expect("restore");
  assert_eq!(metrics(&mut world).outbox_entries.len(), 6, "the next scrape answers again");
}
