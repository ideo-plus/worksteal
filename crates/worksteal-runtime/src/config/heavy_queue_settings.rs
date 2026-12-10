//! `global_limits.heavy_queue` 節の検証済み設定。

use worksteal_domain::DurationSecs;

use super::ConfigErrorCode;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["enabled", "binary_path", "status_timeout_sec"];

/// 重い処理の待ち行列 `heavy-queue` の参照設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HeavyQueueSettings {
  /// `heavy-queue` を参照するか。
  pub enabled: bool,
  /// `heavy-queue` 実行ファイルのパス（有効時は非空）。
  pub binary_path: String,
  /// `heavy-queue status` のタイムアウト（`1..=60` 秒）。
  pub status_timeout_sec: DurationSecs,
}

impl HeavyQueueSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, parent: &MappingReader<'_>) -> Option<Self> {
    let section = parent.section(ctx, "heavy_queue", KEYS);
    let enabled = section.boolean(ctx, "enabled", true);
    let binary_path = section.text(ctx, "binary_path", Some("heavy-queue"), true);
    let timeout = section.integer(ctx, "status_timeout_sec", IntSpec { min: 1, max: 60, default: Some(5) });
    let (enabled, binary_path) = (enabled?, binary_path?);
    if enabled && binary_path.is_empty() {
      let message = "binary_path must be non-empty while heavy_queue is enabled";
      ctx.reject(ConfigErrorCode::InvalidFormat, section.path("binary_path"), message);
      return None;
    }
    Some(Self { enabled, binary_path, status_timeout_sec: DurationSecs::new(timeout?) })
  }
}
