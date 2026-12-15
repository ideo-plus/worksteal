//! `--dry-run` 用の読み取り専用の入口。書き込み可能な接続をプロセス内に作らない。

use std::path::Path;

use rusqlite::Connection;

use super::confirm_not_started::preview_confirm;
use super::schema_ddl::{APPLICATION_ID, USER_VERSION};
use super::sqlite_store::{read_meta, verify_schema};
use super::{
  AuditEventRow, ConfirmNotStartedOutcome, HydrationInput, IdempotencyKey, ShellRecords, StoreBinding, StoreError,
  StoredMeta, shell_reader, state_reader,
};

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

  /// `events` 用：監査行を `id` の昇順で読む。`since` があればそれより後の行の先頭から、無ければ末尾から
  /// `limit` 行まで。DB の主ファイルがまだ無いときは `None`（作らない。空でない `-wal` だけが残る状態は誤り）。
  pub fn audit_events(path: &Path, since: Option<i64>, limit: u32) -> Result<Option<Vec<AuditEventRow>>, StoreError> {
    if super::database_files::main_length(path)?.is_none() {
      return Ok(None);
    }
    let connection = open_read_only(path)?;
    verify_schema(&connection)?;
    let columns = "id, commit_seq, occurred_at, repo_id, task_key, epoch, event_type, summary";
    let sql = match since {
      | Some(_) => format!("SELECT {columns} FROM audit_events WHERE id > ?1 ORDER BY id LIMIT ?2"),
      | None => format!(
        "SELECT * FROM (SELECT {columns} FROM audit_events WHERE ?1 IS NULL ORDER BY id DESC LIMIT ?2) ORDER BY id"
      ),
    };
    let rows = {
      let mut statement = connection.prepare(&sql)?;
      let mapped = statement.query_map(rusqlite::params![since, limit], |row| {
        Ok(AuditEventRow {
          id: row.get(0)?,
          commit_seq: row.get(1)?,
          occurred_at: row.get(2)?,
          repo: row.get(3)?,
          task: row.get(4)?,
          epoch: row.get(5)?,
          event_type: row.get(6)?,
          summary: row.get(7)?,
        })
      })?;
      mapped.collect::<Result<Vec<_>, _>>()?
    };
    connection.close().map_err(|(_, error)| StoreError::Sqlite(error))?;
    Ok(Some(rows))
  }

  /// `confirm-not-started --dry-run` 用：読み取り専用で対象を検証する（副作用 0）。
  pub fn preview_confirm_not_started(
    path: &Path,
    key: &IdempotencyKey,
  ) -> Result<ConfirmNotStartedOutcome, StoreError> {
    let connection = open_read_only(path)?;
    verify_schema(&connection)?;
    let outcome = preview_confirm(&connection, key)?;
    connection.close().map_err(|(_, error)| StoreError::Sqlite(error))?;
    Ok(outcome)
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
  super::database_files::main_length(path)?.ok_or_else(|| StoreError::Io(std::io::ErrorKind::NotFound.into()))?;
  let connection = super::database_files::open_reader(path)?;
  let application_id: i64 = connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
  let user_version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
  if (application_id, user_version) != (APPLICATION_ID, USER_VERSION) {
    return Err(StoreError::ForeignDatabase { application_id, user_version });
  }
  Ok(connection)
}
