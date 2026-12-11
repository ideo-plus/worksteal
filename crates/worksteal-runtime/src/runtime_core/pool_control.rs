//! プール・デーモン全体の制御操作。

use crate::{RepoId, WorkerId};

/// プールとデーモン全体への運用操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PoolControl {
  /// リポジトリを一時停止する。
  Pause {
    /// 対象リポジトリ。
    repo: RepoId,
  },
  /// リポジトリの一時停止を解く。
  Resume {
    /// 対象リポジトリ。
    repo: RepoId,
  },
  /// 全体の一時停止を切り替える。
  SetGlobalPause {
    /// 一時停止するか。
    paused: bool,
  },
  /// `Faulted` のワーカーを戻す。
  RecoverWorker {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象ワーカー。
    worker: WorkerId,
  },
  /// 1 本割当を 1 回だけ行う（作業ツリー検査は通す。ゲート対象のプールでは拒否する）。
  ScheduleWorker {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 割り当てるワーカー。
    worker: WorkerId,
  },
  /// 1 本割当を確定せずに試す（読み取りのみ）。
  PlanSchedule {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 割り当てるワーカー。
    worker: WorkerId,
  },
}
