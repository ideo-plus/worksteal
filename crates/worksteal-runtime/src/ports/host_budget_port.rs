//! ホスト資源の観測口。

use super::{HostBudgetSample, PortError, WorktreeActivity, WorktreePath};

/// ホスト資源と作業ツリーの活動を読む。
pub trait HostBudgetPort {
  /// `kern.num_files` 比と heavy-queue の実行中 Lean / Apalache 数。
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError>;
  /// 作業ツリー内のプロセスと heavy-queue の札の有無（複合ハートビート用）。
  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError>;

  /// 複数の作業ツリーの活動を `worktrees` と同じ順で返す（REV31-006）。実装は 1 ティックに 1 回だけ呼ばれる前提で、
  /// 外部コマンド（`lsof`）の実行を作業ツリーの数だけ重ねない。既定の実装は `probe_activity` を順に呼ぶ。
  fn probe_activities(&mut self, worktrees: &[WorktreePath]) -> Result<Vec<WorktreeActivity>, PortError> {
    worktrees.iter().map(|worktree| self.probe_activity(worktree)).collect()
  }
}
