//! 再読込で変わる `max_workers`（縮小は 3c で現行 `Busy` 数と照合する候補）。

use worksteal_domain::MaxWorkers;

use super::FieldPath;

/// 既存リポジトリの `max_workers` 変更。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MaxWorkersChange {
  /// `owner/repo` 形式のリポジトリ名。
  pub repo: String,
  /// 新設定での `repositories[i].max_workers` のパス。
  pub path: FieldPath,
  /// 現行の値。
  pub current: MaxWorkers,
  /// 新設定の値。
  pub requested: MaxWorkers,
}

impl MaxWorkersChange {
  /// 枠を縮小する変更かを返す。
  pub fn is_shrink(&self) -> bool {
    self.requested < self.current
  }
}
