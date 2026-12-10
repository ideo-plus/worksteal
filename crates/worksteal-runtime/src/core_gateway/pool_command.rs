//! プールの追加・削除・停止と、デーモン全体の設定。

use worksteal_domain::{GlobalHostBudget, MaxWorkers};

use crate::{RepoId, WorkerId};

/// プール単位またはデーモン全体の操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PoolCommand {
  /// `SchedulerState::add_pool`（空のプールを追加する）。
  Add {
    /// 追加するリポジトリ。
    repo: RepoId,
    /// 同時稼働ワーカー数の上限。
    max_workers: MaxWorkers,
  },
  /// `SchedulerState::remove_pool`。
  Remove {
    /// 削除するリポジトリ。
    repo: RepoId,
  },
  /// `SchedulerState::register_worker`（`WorkerKey` はプール横断で一意に発行する）。
  RegisterWorker {
    /// 登録先リポジトリ。
    repo: RepoId,
    /// 登録するワーカー。
    worker: WorkerId,
  },
  /// `set_pool_paused`。
  SetPaused {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 一時停止するか。
    paused: bool,
  },
  /// `pause_repo`。
  Pause {
    /// 対象リポジトリ。
    repo: RepoId,
  },
  /// `resume_repo`。
  Resume {
    /// 対象リポジトリ。
    repo: RepoId,
  },
  /// `apply_max_workers_reload`。
  ReloadMaxWorkers {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 新しい上限。
    max_workers: MaxWorkers,
  },
  /// `SchedulerState::set_global_paused`。
  SetGlobalPaused {
    /// 全体を一時停止するか。
    paused: bool,
  },
  /// `SchedulerState::set_host_budget`（永続化しない揮発値）。
  SetHostBudget {
    /// 最新のホスト資源予算。
    budget: GlobalHostBudget,
  },
}
