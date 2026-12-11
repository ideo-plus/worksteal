//! ホスト資源の観測口。

use super::{HostBudgetSample, PortError, WorktreeActivity, WorktreePath};

/// ホスト資源と作業ツリーの活動を読む。
pub trait HostBudgetPort {
  /// `kern.num_files` 比と heavy-queue の実行中 Lean / Apalache 数。
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError>;
  /// 作業ツリー内のプロセスと heavy-queue の札の有無（複合ハートビート用）。
  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError>;
}
