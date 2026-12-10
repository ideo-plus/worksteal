//! SQLite WAL ストアの接続・スキーマ初期化・保存・読込。

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, TransactionBehavior};

use super::schema_ddl::{APPLICATION_ID, SCHEMA_DDL, USER_VERSION};
use super::{HydrationInput, StoreError, state_reader, step_writer};
use crate::PreparedStep;

/// 単一ライターの SQLite ストア。書き込み接続はイベントループのスレッドだけが持つ。
#[derive(Debug)]
pub struct SqliteStore {
  connection: Connection,
}

impl SqliteStore {
  /// DB を開き、接続ごとの PRAGMA を設定し、空ならスキーマを作り、既存ならスキーマの一致を検査する。
  ///
  /// `journal_mode` が `wal` にならない、`application_id`・`user_version` が違う、スキーマが違う場合は
  /// Fail-First で拒否する（マイグレーションはしない）。
  pub fn open(path: &Path, busy_timeout_ms: u32, config_hash: &str) -> Result<Self, StoreError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
      std::fs::create_dir_all(parent).map_err(StoreError::Io)?;
    }
    let mut connection = Connection::open(path)?;
    configure(&connection, busy_timeout_ms)?;
    let application_id: i64 = connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let user_version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let objects: i64 = connection.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;
    match (application_id, user_version) {
      | (0, 0) if objects == 0 => initialize(&mut connection, config_hash)?,
      | (APPLICATION_ID, USER_VERSION) => verify_schema(&connection)?,
      | _ => return Err(StoreError::ForeignDatabase { application_id, user_version }),
    }
    Ok(Self { connection })
  }

  /// 全表を読み、行データを返す（ドメインの集約は組まない）。
  pub fn load(&self) -> Result<HydrationInput, StoreError> {
    state_reader::read_all(&self.connection)
  }

  /// 準備済みステップを 1 トランザクションで書く。`commit_seq` が基点と一致しなければ何も書かない。
  pub fn commit(&mut self, step: &PreparedStep) -> Result<(), StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    step_writer::write_step(&tx, step)?;
    tx.commit()?;
    Ok(())
  }
}

fn configure(connection: &Connection, busy_timeout_ms: u32) -> Result<(), StoreError> {
  let mode: String = connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
  if !mode.eq_ignore_ascii_case("wal") {
    return Err(StoreError::WalUnavailable { mode });
  }
  connection.pragma_update(None, "synchronous", "FULL")?;
  connection.pragma_update(None, "foreign_keys", "ON")?;
  connection.pragma_update(None, "trusted_schema", "OFF")?;
  connection.busy_timeout(Duration::from_millis(u64::from(busy_timeout_ms)))?;
  Ok(())
}

fn initialize(connection: &mut Connection, config_hash: &str) -> Result<(), StoreError> {
  let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
  tx.execute_batch(SCHEMA_DDL)?;
  tx.pragma_update(None, "application_id", APPLICATION_ID)?;
  tx.pragma_update(None, "user_version", USER_VERSION)?;
  tx.execute(
    "INSERT INTO scheduler_meta (id, next_epoch, global_paused, config_hash, commit_seq) VALUES (1, 1, 0, ?1, 0)",
    [config_hash],
  )?;
  tx.commit()?;
  Ok(())
}

/// `sqlite_schema` の定義を、`SCHEMA_DDL` から作った空の DB の定義と比べる。
fn verify_schema(connection: &Connection) -> Result<(), StoreError> {
  let expected = Connection::open_in_memory()?;
  expected.execute_batch(SCHEMA_DDL)?;
  if schema_fingerprint(connection)? == schema_fingerprint(&expected)? {
    Ok(())
  } else {
    Err(StoreError::SchemaMismatch)
  }
}

fn schema_fingerprint(connection: &Connection) -> Result<Vec<(String, String, String)>, StoreError> {
  let mut statement =
    connection.prepare("SELECT type, name, sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY type, name")?;
  let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
  Ok(rows.collect::<Result<Vec<_>, _>>()?)
}
