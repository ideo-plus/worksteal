//! `global_limits` 節の検証済み設定。

use worksteal_domain::Permille;

use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["max_kern_num_files_ratio"];

/// 全リポジトリ横断のホスト資源上限。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GlobalLimitsSettings {
  /// `kern.num_files` 使用率の上限（`50..=800` 千分率）。
  pub max_kern_num_files_ratio: Permille,
}

impl GlobalLimitsSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "global_limits", KEYS);
    let ratio = section.permille(ctx, "max_kern_num_files_ratio", IntSpec { min: 50, max: 800, default: Some(500) });
    Some(Self { max_kern_num_files_ratio: Permille::new(u16::try_from(ratio?).ok()?).ok()? })
  }
}
