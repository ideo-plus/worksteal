//! 全リポジトリ横断で適用するホスト資源予算。

use crate::Permille;

/// `kern.num_files` 使用率および Lean / Apalache 同時実行数の予算状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalHostBudget {
  /// 現在の `kern.num_files` 使用率（千分率）。
  pub kern_num_files_ratio_permille: Permille,
  /// 許容上限の `kern.num_files` 使用率（千分率、既定 `500`）。
  pub max_kern_num_files_permille: Permille,
  /// 現在稼働中の Lean ビルド数。
  pub active_lean_builds: u16,
  /// 同時 Lean ビルド上限（既定 `1`）。
  pub max_lean_builds: u16,
  /// 現在稼働中の Apalache 実行数。
  pub active_apalache_runs: u16,
  /// 同時 Apalache 実行上限（既定 `1`）。
  pub max_apalache_runs: u16,
}

impl GlobalHostBudget {
  /// すべてのホスト資源が上限未満であり、新規割当・新規ワーカー起動を許可できるかを返す。
  pub const fn allows_dispatch(&self) -> bool {
    self.kern_num_files_ratio_permille.get() < self.max_kern_num_files_permille.get()
      && self.active_lean_builds < self.max_lean_builds
      && self.active_apalache_runs < self.max_apalache_runs
  }
}
