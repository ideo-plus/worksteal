//! 結合テストの共通部品。

use std::path::PathBuf;

use tempfile::TempDir;
use worksteal_domain::{
  DomainEffect, EscalationReason, GlobalHostBudget, MaxWorkers, Permille, SchedulerState, TimestampSecs,
};
use worksteal_runtime::{
  ChildWorktreePlan, CommitBatch, CoreGateway, GatewayCommand, IdempotencyKey, InterruptOrder, KeyInternTable,
  LaunchOrder, LieutenantMessage, LieutenantNotice, ModelName, OutboxPayload, OutboxRecord, PoolCommand, PreparedStep,
  RepoId, SqliteStore, TaskUlid, WorkerId, WorkerLaunch, WorktreeAssignment, WorktreeBase,
};

pub struct Fixture {
  pub dir: TempDir,
  pub store: SqliteStore,
  pub gateway: CoreGateway,
}

impl Fixture {
  pub fn new() -> Self {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = SqliteStore::open(&db_path(&dir), 5_000).expect("open store");
    let gateway = CoreGateway::hydrate(store.load().expect("load"), budget(true)).expect("hydrate empty");
    Self { dir, store, gateway }
  }

  pub fn path(&self) -> PathBuf {
    db_path(&self.dir)
  }

  /// prepare → 永続化 → 確定。拒否された遷移は `false`。
  pub fn apply(&mut self, command: GatewayCommand, now: u64) -> bool {
    let Ok(step) = self.gateway.prepare(command, TimestampSecs::new(now)) else {
      return false;
    };
    let batch = CommitBatch { outbox: effect_rows(&step), ..CommitBatch::default() };
    let receipt = self.store.commit(step, &batch).map_err(|failure| failure.0).expect("persist prepared step");
    self.gateway.commit(receipt.step).expect("commit prepared step");
    true
  }

  pub fn raw(&self) -> rusqlite::Connection {
    let connection = rusqlite::Connection::open(self.path()).expect("raw connection");
    connection.pragma_update(None, "foreign_keys", "ON").expect("foreign keys");
    connection
  }

  /// DB を開き直して（スキーマ一致の検査を通して）復元した状態。
  pub fn reopened(&self) -> CoreGateway {
    let store = SqliteStore::open(&self.path(), 5_000).expect("reopen store");
    CoreGateway::hydrate(store.load().expect("load"), self.gateway.scheduler().host_budget).expect("hydrate")
  }

  /// DB から復元した状態（揮発値の `host_budget` は現在の値を渡す）。
  pub fn reloaded(&self) -> CoreGateway {
    CoreGateway::hydrate(self.store.load().expect("load"), self.gateway.scheduler().host_budget).expect("hydrate")
  }
}

/// 復元した状態の比較用。別のストアから復元したゲートウェイは所有元が違うので、`==` ではなく状態だけを比べる。
pub fn state_of(gateway: &CoreGateway) -> (SchedulerState, KeyInternTable, u64) {
  (gateway.scheduler().clone(), gateway.interns().clone(), gateway.commit_seq())
}

fn db_path(dir: &TempDir) -> PathBuf {
  dir.path().join("nested").join("worksteal.db")
}

pub fn budget(healthy: bool) -> GlobalHostBudget {
  GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(if healthy { 100 } else { 900 }).expect("permille"),
    max_kern_num_files_permille: Permille::new(500).expect("permille"),
    active_lean_builds: 0,
    max_lean_builds: 1,
    active_apalache_runs: 0,
    max_apalache_runs: 1,
  }
}

pub fn repo(name: &str) -> RepoId {
  RepoId::parse(name).expect("repo id")
}

pub fn worker(name: &str) -> WorkerId {
  WorkerId::parse(name).expect("worker id")
}

pub fn add_pool(name: &str, max_workers: u16) -> GatewayCommand {
  GatewayCommand::Pool(PoolCommand::Add { repo: repo(name), max_workers: MaxWorkers::new(max_workers).expect("mw") })
}

pub fn register(repo_name: &str, worker_name: &str) -> GatewayCommand {
  GatewayCommand::Pool(PoolCommand::RegisterWorker { repo: repo(repo_name), worker: worker(worker_name) })
}

/// 効果を Outbox 行にする（`RuntimeCore` の描画と同じ冪等キーの形。配送内容は試験用の固定値）。
pub fn effect_rows(step: &PreparedStep) -> Vec<OutboxRecord> {
  let Some(repo_key) = step.outcome_repo() else { return Vec::new() };
  let repo = step.interns().repo_id(repo_key).expect("repo of effects").clone();
  let seq = step.base_seq() + 1;
  step.effects().iter().enumerate().map(|(index, effect)| effect_row(effect, &repo, step, seq, index)).collect()
}

fn effect_row(effect: &DomainEffect, repo: &RepoId, step: &PreparedStep, seq: u64, index: usize) -> OutboxRecord {
  let worker = |key| step.interns().worker_id(key).expect("worker id").clone();
  let (key, payload) = match effect {
    | DomainEffect::SpawnWorker { worker_key, task_key, epoch }
    | DomainEffect::ResumeWorker { worker_key, task_key, epoch } => {
      let task = TaskUlid::from_key(*task_key);
      let key = IdempotencyKey::parse(&format!("spawn:{repo}:{task}:{}", epoch.get())).expect("key");
      let launch = WorkerLaunch {
        repo: repo.clone(),
        issues: Vec::new(),
        pr: None,
        orca_repo_id: "orca-repo".to_string(),
        worker: worker(*worker_key),
        task: task.clone(),
        epoch: *epoch,
        resume: matches!(effect, DomainEffect::ResumeWorker { .. }),
        model: ModelName::parse("test-model").expect("model"),
        worktree: WorktreeAssignment::NewChild(ChildWorktreePlan {
          repo: repo.clone(),
          base: WorktreeBase::DefaultBranch,
          task,
          epoch: *epoch,
        }),
        idempotency_key: key.clone(),
      };
      (key, OutboxPayload::Launch(LaunchOrder { agent: None, launch, record_start: false }))
    },
    | DomainEffect::InterruptWorker { worker_key, task_key, stale_epoch } => {
      let task = TaskUlid::from_key(*task_key);
      let key = IdempotencyKey::parse(&format!("interrupt:{repo}:{task}:{}", stale_epoch.get())).expect("key");
      let order = InterruptOrder {
        channel: None,
        target_bot: None,
        lookup_run: None,
        repo: repo.clone(),
        worker: worker(*worker_key),
        dispatch: None,
        task,
        stale_epoch: *stale_epoch,
      };
      (key, OutboxPayload::Interrupt(order))
    },
    | DomainEffect::NotifyLieutenant { task_key, pr_number, reason, unclosed_issues } => {
      let task = TaskUlid::from_key(*task_key);
      let key =
        IdempotencyKey::parse(&format!("notify:{repo}:{task}:{}:{seq}:{index}", reason_code(*reason))).expect("key");
      let body = LieutenantNotice::Escalated {
        task,
        reason: *reason,
        pr: *pr_number,
        unclosed_issues: unclosed_issues.clone(),
        worktree: None,
      };
      let message = LieutenantMessage {
        channel: None,
        idempotency_key: key.clone(),
        repo: repo.clone(),
        target_bot: "bot".to_string(),
        body,
      };
      (key, OutboxPayload::Notice(message))
    },
  };
  OutboxRecord::pending(key, repo.clone(), payload)
}

fn reason_code(reason: EscalationReason) -> String {
  match reason {
    | EscalationReason::PoisonPill { .. } => "PoisonPill".to_string(),
    | EscalationReason::RestrictedAction(action) => format!("RestrictedAction:{action:?}"),
    | EscalationReason::UnpushedDiffUnsafe => "UnpushedDiffUnsafe".to_string(),
    | EscalationReason::UnclosedIssuesAfterMerge => "UnclosedIssuesAfterMerge".to_string(),
  }
}
