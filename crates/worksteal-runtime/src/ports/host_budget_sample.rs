//! ホスト資源の観測値。

use worksteal_domain::Permille;

/// ホスト資源の観測値。上限は設定から核が足して全体予算を組む。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostBudgetSample {
  /// `kern.num_files` の使用比（千分率）。
  pub kern_num_files_ratio: Permille,
  /// heavy-queue で実行中の Lean ビルド数。
  pub active_lean_builds: u16,
  /// heavy-queue で実行中の Apalache 実行数。
  pub active_apalache_runs: u16,
}
