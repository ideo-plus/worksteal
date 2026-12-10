//! `global_limits` 節の検証済み設定。

use worksteal_domain::Permille;

use super::HeavyQueueSettings;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;

const KEYS: &[&str] =
  &["max_kern_num_files_ratio", "max_concurrent_lean_builds", "max_concurrent_apalache_runs", "heavy_queue"];

/// 全リポジトリ横断のホスト資源上限。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GlobalLimitsSettings {
  /// `kern.num_files` 使用率の上限（`50..=800` 千分率）。
  pub max_kern_num_files_ratio: Permille,
  /// 同時 Lean ビルド数の上限（`1..=16`）。
  pub max_concurrent_lean_builds: u8,
  /// 同時 Apalache 実行数の上限（`1..=16`）。
  pub max_concurrent_apalache_runs: u8,
  /// `heavy-queue` の参照設定。
  pub heavy_queue: HeavyQueueSettings,
}

impl GlobalLimitsSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "global_limits", KEYS);
    let ratio = section.permille(ctx, "max_kern_num_files_ratio", IntSpec { min: 50, max: 800, default: Some(500) });
    let concurrency = IntSpec { min: 1, max: 16, default: Some(1) };
    let lean = section.integer(ctx, "max_concurrent_lean_builds", concurrency);
    let apalache = section.integer(ctx, "max_concurrent_apalache_runs", concurrency);
    let heavy_queue = HeavyQueueSettings::read(ctx, &section);
    Some(Self {
      max_kern_num_files_ratio: Permille::new(u16::try_from(ratio?).ok()?).ok()?,
      max_concurrent_lean_builds: u8::try_from(lean?).ok()?,
      max_concurrent_apalache_runs: u8::try_from(apalache?).ok()?,
      heavy_queue: heavy_queue?,
    })
  }
}
