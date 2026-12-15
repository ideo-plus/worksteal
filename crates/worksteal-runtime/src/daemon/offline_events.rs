//! `worksteal events`：デーモンなしで、DB の監査表を読み取り専用で読む。

use std::path::Path;

use super::SecretsNotRead;
use crate::{AuditEventRow, ReadOnlySnapshot, StartupOutcome, StoreError};

/// 監査行の読み取り。
#[derive(Debug, Clone, Copy)]
pub struct OfflineEvents;

impl OfflineEvents {
  /// 設定を検証し（失敗は終了コード 2）、DB を読み取り専用で開いて監査行を読む（失敗は 3）。DB がまだ無ければ
  /// `None`（DB を作らない）。秘密は読まない。
  pub fn read(
    config_path: &Path,
    since: Option<i64>,
    limit: u32,
  ) -> Result<Option<Vec<AuditEventRow>>, StartupOutcome> {
    let config = StartupOutcome::validate_config(config_path, &SecretsNotRead)?;
    ReadOnlySnapshot::audit_events(&config.database_path(), since, limit).map_err(|error| match error {
      | StoreError::IncompleteWal => StartupOutcome::incomplete_wal(),
      | _ => StartupOutcome::runtime_failure("database_unreadable", "the database cannot be read", false),
    })
  }
}
