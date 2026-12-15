//! 全リポジトリ横断で適用するホスト資源予算。

use crate::Permille;

/// `kern.num_files` 使用率の予算状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalHostBudget {
  /// 現在の `kern.num_files` 使用率（千分率）。
  pub kern_num_files_ratio_permille: Permille,
  /// 許容上限の `kern.num_files` 使用率（千分率、既定 `500`）。
  pub max_kern_num_files_permille: Permille,
}

impl GlobalHostBudget {
  /// `kern.num_files` 使用率が上限未満であり、新規割当・新規ワーカー起動を許可できるかを返す。
  pub const fn allows_dispatch(&self) -> bool {
    self.kern_num_files_ratio_permille.get() < self.max_kern_num_files_permille.get()
  }
}
