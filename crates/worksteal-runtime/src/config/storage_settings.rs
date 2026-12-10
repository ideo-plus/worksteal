//! `storage` 節の検証済み設定。

use worksteal_domain::DurationSecs;

use super::ConfigErrorCode;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;

const KEYS: &[&str] =
  &["sqlite_path", "wal_mode", "busy_timeout_ms", "retention_days", "webhook_dedup_ttl_sec", "snapshot_interval_sec"];

/// SQLite WAL 永続ストアの設定（`wal_mode` は `true` 以外を拒否するため保持しない）。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StorageSettings {
  /// SQLite ファイルのパス（再読込不可、`:memory:` 禁止）。
  pub sqlite_path: String,
  /// SQLite のビジータイムアウト（`100..=60000` ミリ秒）。
  pub busy_timeout_ms: u32,
  /// 監査・履歴の保持日数（`1..=365`）。
  pub retention_days: u16,
  /// `webhook_dedup` の保持 TTL（`300..=2592000` 秒）。
  pub webhook_dedup_ttl_sec: DurationSecs,
  /// スナップショット間隔（`30..=86400` 秒）。
  pub snapshot_interval_sec: DurationSecs,
}

impl StorageSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "storage", KEYS);
    let sqlite_path = section.text(ctx, "sqlite_path", None, false).filter(|path| {
      let in_memory = path == ":memory:";
      if in_memory {
        ctx.reject(ConfigErrorCode::ForbiddenValue, section.path("sqlite_path"), "`:memory:` loses state on restart");
      }
      !in_memory
    });
    let wal_mode = section.boolean(ctx, "wal_mode", true).filter(|wal| {
      if !wal {
        ctx.reject(ConfigErrorCode::ForbiddenValue, section.path("wal_mode"), "wal_mode must be true for crash safety");
      }
      *wal
    });
    let busy = section.integer(ctx, "busy_timeout_ms", IntSpec { min: 100, max: 60_000, default: Some(5_000) });
    let retention = section.integer(ctx, "retention_days", IntSpec { min: 1, max: 365, default: Some(30) });
    let ttl_spec = IntSpec { min: 300, max: 2_592_000, default: Some(86_400) };
    let ttl = section.integer(ctx, "webhook_dedup_ttl_sec", ttl_spec);
    let snapshot = section.integer(ctx, "snapshot_interval_sec", IntSpec { min: 30, max: 86_400, default: Some(300) });
    wal_mode?;
    Some(Self {
      sqlite_path: sqlite_path?,
      busy_timeout_ms: u32::try_from(busy?).ok()?,
      retention_days: u16::try_from(retention?).ok()?,
      webhook_dedup_ttl_sec: DurationSecs::new(ttl?),
      snapshot_interval_sec: DurationSecs::new(snapshot?),
    })
  }
}
