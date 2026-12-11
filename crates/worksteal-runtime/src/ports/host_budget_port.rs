//! ホスト資源の観測口。

use super::{ActivityProbe, HostBudgetSample, PortError, WorktreeActivity, WorktreePath};

/// ホスト資源と作業ツリーの活動を読む。
pub trait HostBudgetPort {
  /// `kern.num_files` 比と heavy-queue の実行中 Lean / Apalache 数。
  fn sample_budget(&mut self) -> Result<HostBudgetSample, PortError>;
  /// 作業ツリー内のプロセスと heavy-queue の札の有無（複合ハートビート用）。
  fn probe_activity(&mut self, worktree: &WorktreePath) -> Result<WorktreeActivity, PortError>;

  /// 複数の作業ツリーの活動を `worktrees` と同じ順で返す（REV31-006）。実装は 1 ティックに 1 回だけ呼ばれる前提で、
  /// 外部コマンド（`lsof`）の実行を作業ツリーの数だけ重ねない。プロセスの走査の失敗は結果の中で別に返し、
  /// 読めた活動は捨てない。既定の実装は `probe_activity` を順に呼び、失敗した作業ツリーは活動なしにする。
  fn probe_activities(&mut self, worktrees: &[WorktreePath]) -> ActivityProbe {
    let mut probe = ActivityProbe::default();
    for worktree in worktrees {
      let activity = self.probe_activity(worktree).unwrap_or_else(|error| {
        probe.process_scan_failure.get_or_insert(error);
        WorktreeActivity::default()
      });
      probe.activities.push(activity);
    }
    probe
  }
}
