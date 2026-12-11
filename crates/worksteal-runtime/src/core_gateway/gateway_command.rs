//! `CoreGateway::prepare` へ渡す全コマンド。

use super::{FencedReport, ObservationCommand, PoolCommand, TaskCommand, TickCommand, WorkerCommand};
use crate::RepoId;

/// `CoreGateway` が受け付ける遷移の指示。集約の値は運ばず、キー・スカラー・観測値だけを運ぶ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayCommand {
  /// タスク操作。
  Task {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 操作。
    command: TaskCommand,
  },
  /// GitHub 観測。
  Observation {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 観測。
    command: ObservationCommand,
  },
  /// フェンシング付き報告。
  Fenced {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 報告。
    report: FencedReport,
  },
  /// ワーカー操作。
  Worker {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 操作。
    command: WorkerCommand,
  },
  /// 時刻系遷移と割当。
  Tick {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 操作。
    command: TickCommand,
  },
  /// プールの追加・削除・停止とデーモン全体の設定。
  Pool(PoolCommand),
}
