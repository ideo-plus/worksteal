//! `worker_dispatches` の 1 行（タスクの担当の履歴）。

use worksteal_domain::{FencingEpoch, TimestampSecs};

use crate::{DispatchId, RepoId, TaskUlid, WorkerId, WorktreePath};

/// 起動命令を配送へ出した記録。配送前に `dispatch`・`worktree` なしで書き、起動を確認したら埋める。
///
/// 配送へ出した時点で書くので、起動の応答を記録する前に落ちても「前の担当がいたかもしれない」ことは残る
/// （再割当の作業ツリー検査と旧担当への中断を飛ばさない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchRecord {
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// 担当ワーカー。
  pub worker: WorkerId,
  /// 担当の世代。
  pub epoch: FencingEpoch,
  /// 対象タスク。
  pub task: TaskUlid,
  /// Orca の dispatch（起動を確認するまで `None`）。
  pub dispatch: Option<DispatchId>,
  /// Run 切替をまたいだ担当の冪等印を照合する Run。
  pub lookup_run: Option<String>,
  /// ワーカーに渡した作業ツリー（確定するまで `None`）。
  pub worktree: Option<WorktreePath>,
  /// 配送へ出した時刻。
  pub started_at: TimestampSecs,
}
