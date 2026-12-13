//! `--dry-run` 用の読み取り専用の入口。書き込み可能な接続をプロセス内に作らない。

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use super::schema_ddl::{APPLICATION_ID, USER_VERSION};
use super::sqlite_store::{read_meta, verify_schema};
use super::{HydrationInput, ShellRecords, StoreBinding, StoreError, StoredMeta, shell_reader, state_reader};

/// DB を `SQLITE_OPEN_READ_ONLY` で開いて状態を読み、すぐに閉じる。
///
/// DB 本体のファイル（表の行）には 1 バイトも書かない（WAL のチェックポイントも起きない）。チェックポイントされて
/// いない WAL が残っていれば、その内容も読む。ただし WAL モードの DB を、デーモンを止めた後（`-wal`・`-shm` が
/// 消えた状態）にこの経路で開くと、SQLite は読み取りのために空の `-wal` と共有メモリの索引（`-shm`）を作り、
/// 閉じた後も残しうる（REV47-002）。稼働中のデーモンと競合しうる `immutable=1` は使わない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOnlySnapshot;

impl ReadOnlySnapshot {
  /// 全表を 1 つの読み取りトランザクションで読み、ドメインの行データと Shell 側の行（未完了の Outbox・担当の履歴・
  /// Webhook の処理済み記録）を返す。`worksteal` の DB でない・スキーマ指紋が違う（`doctor` と同じ判定。REV47-013）
  /// ときは拒否する。
  pub fn load(path: &Path) -> Result<(HydrationInput, ShellRecords), StoreError> {
    let connection = open_read_only(path)?;
    verify_schema(&connection)?;
    let tx = connection.unchecked_transaction()?;
    let input = state_reader::read_all(&tx, StoreBinding::fresh())?;
    let shell = shell_reader::read_shell(&tx)?;
    verify_delivered_spawn_dispatches(&tx)?;
    tx.finish()?;
    connection.close().map_err(|(_, error)| StoreError::Sqlite(error))?;
    Ok((input, shell))
  }

  /// `doctor` 用：`worksteal` の DB であること・スキーマ指紋が一致することを確かめ、Run の記録と未完了の起動命令の
  /// 数を読む（書き込まない）。
  pub fn inspect(path: &Path) -> Result<StoredMeta, StoreError> {
    let connection = open_read_only(path)?;
    verify_schema(&connection)?;
    let meta = read_meta(&connection)?;
    connection.close().map_err(|(_, error)| StoreError::Sqlite(error))?;
    Ok(meta)
  }
}

fn verify_delivered_spawn_dispatches(tx: &Connection) -> Result<(), StoreError> {
  let orphan: Option<String> = tx
    .query_row(
      "SELECT o.idempotency_key
       FROM outbox_entries o
       WHERE o.effect_type = 'SpawnWorker'
         AND o.status = 'delivered'
         AND NOT EXISTS (
           SELECT 1 FROM worker_dispatches d
           WHERE d.repo_id = o.repo_id
             AND d.task_key = o.task_key
             AND d.epoch = o.epoch
         )
       LIMIT 1",
      [],
      |row| row.get(0),
    )
    .map_or_else(
      |err| if matches!(err, rusqlite::Error::QueryReturnedNoRows) { Ok(None) } else { Err(StoreError::Sqlite(err)) },
      |key| Ok(Some(key)),
    )?;
  if let Some(key) = orphan {
    return Err(StoreError::Corrupt { column: "outbox_entries.idempotency_key", value: key });
  }
  Ok(())
}

fn open_read_only(path: &Path) -> Result<Connection, StoreError> {
  let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI;
  let connection = Connection::open_with_flags(path, flags)?;
  let application_id: i64 = connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
  let user_version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
  if (application_id, user_version) != (APPLICATION_ID, USER_VERSION) {
    return Err(StoreError::ForeignDatabase { application_id, user_version });
  }
  Ok(connection)
}
