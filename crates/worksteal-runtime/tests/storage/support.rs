//! 結合テストの共通部品。

use std::path::PathBuf;

use tempfile::TempDir;
use worksteal_domain::{GlobalHostBudget, MaxWorkers, Permille, SchedulerState, TimestampSecs};
use worksteal_runtime::{CoreGateway, GatewayCommand, KeyInternTable, PoolCommand, RepoId, SqliteStore, WorkerId};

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
    let persisted = self.store.commit(step).map_err(|failure| failure.0).expect("persist prepared step");
    self.gateway.commit(persisted).expect("commit prepared step");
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
