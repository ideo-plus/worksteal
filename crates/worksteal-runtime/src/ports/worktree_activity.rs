//! 作業ツリーの活動の観測。

/// 作業ツリーの活動（複合ハートビート用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorktreeActivity {
  /// 作業ツリー内で動くプロセスがあるか。
  pub has_worktree_process: bool,
  /// heavy-queue にこの作業ツリーの札があるか。
  pub has_heavy_queue_job: bool,
}
