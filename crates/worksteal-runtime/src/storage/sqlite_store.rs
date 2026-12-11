//! SQLite WAL ストアの接続・スキーマ初期化・保存・読込。

use std::fs::DirBuilder;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, TransactionBehavior};
use serde_json::json;

use worksteal_domain::TimestampSecs;

use super::column_codec::{corrupt, from_sql_int, to_sql_int};
use super::schema_ddl::{APPLICATION_ID, SCHEMA_DDL, USER_VERSION};
use super::{AcknowledgedLaunch, AuditRecord, OrcaRunBinding, PrunedRows, RELOAD_REJECTED_EVENT, StoredMeta};
use super::{
  CommitBatch, CommitReceipt, HydrationInput, PersistedStep, ShellRecords, StoreBinding, StoreError, batch_writer,
  shell_reader, state_reader, step_writer,
};
use crate::{IdempotencyKey, OutboxStatus, OutboxTransition, PreparedStep, RepoId, TaskUlid};

/// 単一ライターの SQLite ストア。書き込み接続はイベントループのスレッドだけが持つ。
#[derive(Debug)]
pub struct SqliteStore {
  connection: Connection,
  binding: StoreBinding,
}

impl SqliteStore {
  /// DB を開く。まず `application_id`・`user_version`・`sqlite_schema` で識別し、`worksteal` の DB（または空のファイル）と
  /// 分かってから接続ごとの PRAGMA を設定する。空ならスキーマを作り、既存ならスキーマの一致を検査する。
  ///
  /// 他のアプリケーションの DB は、何も書き換えずに `ForeignDatabase` で拒否する。`journal_mode` が `wal` に
  /// ならない、PRAGMA の読み戻しが違う、スキーマが違う場合も Fail-First で拒否する（マイグレーションはしない）。
  /// `config_hash` は初期化時に空文字で入れ、更新は設定を適用する入口が行う。
  pub fn open(path: &Path, busy_timeout_ms: u32) -> Result<Self, StoreError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
      create_private_dir(parent).map_err(StoreError::Io)?;
    }
    let mut connection = Connection::open(path)?;
    let application_id: i64 = connection.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let user_version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let objects: i64 = connection.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;
    let fresh = match (application_id, user_version) {
      | (0, 0) if objects == 0 => true,
      | (APPLICATION_ID, USER_VERSION) => false,
      | _ => return Err(StoreError::ForeignDatabase { application_id, user_version }),
    };
    configure(&connection, busy_timeout_ms)?;
    if fresh {
      initialize(&mut connection)?;
    } else {
      verify_schema(&connection)?;
    }
    Ok(Self { connection, binding: StoreBinding::fresh() })
  }

  /// 書き込み接続の `synchronous`・`foreign_keys`・`trusted_schema` の実値（診断用、読み取りのみ）。
  pub fn connection_pragmas(&self) -> Result<[(&'static str, i64); 3], StoreError> {
    let mut out = [("synchronous", 0), ("foreign_keys", 0), ("trusted_schema", 0)];
    for (pragma, value) in &mut out {
      *value = self.connection.pragma_query_value(None, pragma, |row| row.get(0))?;
    }
    Ok(out)
  }

  /// 全表を 1 つの読み取りトランザクション（`BEGIN DEFERRED`）で読み、行データを返す（ドメインの集約は組まない）。
  pub fn load(&self) -> Result<HydrationInput, StoreError> {
    let tx = self.connection.unchecked_transaction()?;
    let input = state_reader::read_all(&tx, self.binding)?;
    tx.finish()?;
    Ok(input)
  }

  /// 準備済みステップと Shell 側の行の束を 1 トランザクションで書き、永続化の証明 `PersistedStep` を返す。
  ///
  /// このストアから復元したゲートウェイが準備したステップでない場合（`ForeignStep`）や、`commit_seq` が基点と
  /// 一致しないなど書けなかった場合は、何も書かずにエラーと元のステップを返す（組が大きいので箱に入れる）。
  /// 束の Outbox 行は新しい `commit_seq` の `effect_index` 0 から順に置く。
  pub fn commit(
    &mut self,
    step: PreparedStep,
    batch: &CommitBatch,
  ) -> Result<CommitReceipt, Box<(StoreError, PreparedStep)>> {
    if step.binding() != self.binding {
      return Err(Box::new((StoreError::ForeignStep, step)));
    }
    match self.write(&step, batch) {
      | Ok(skipped) => Ok(CommitReceipt { step: PersistedStep::new(step), skipped }),
      | Err(error) => Err(Box::new((error, step))),
    }
  }

  /// ドメインの差分を伴わない行の束（拒否の監査、再読込失敗の通知、Outbox の状態遷移、Webhook の処理済み記録）を
  /// 1 つの小さなトランザクションで書く。新しい Outbox 行は現在の `commit_seq` の空いている位置に置く。
  /// `config_hash` はドメインのステップと一緒にしか書かない（ここでは無視する）。
  pub fn record_side(&mut self, batch: &CommitBatch, at: TimestampSecs) -> Result<Vec<IdempotencyKey>, StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (commit_seq, first_index) = batch_writer::side_position(&tx)?;
    let side = CommitBatch { config_hash: None, ..batch.clone() };
    let skipped = batch_writer::write_batch(&tx, &side, commit_seq, first_index, to_sql_int(at.get(), "created_at")?)?;
    tx.commit()?;
    Ok(skipped)
  }

  /// 保持期限を過ぎた `webhook_dedup` と `audit_events`（再読込失敗の監査行を除く）を 1 トランザクションで消し、
  /// トランザクションの外で `PRAGMA wal_checkpoint(PASSIVE)` を行う（読み手を待たない）。消した行数を返す。
  pub fn prune(
    &mut self,
    webhook_before: TimestampSecs,
    audit_before: TimestampSecs,
  ) -> Result<PrunedRows, StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let webhooks = tx.execute(
      "DELETE FROM webhook_dedup WHERE received_at < ?1",
      [to_sql_int(webhook_before.get(), "received_at")?],
    )?;
    let audits = tx.execute(
      "DELETE FROM audit_events WHERE occurred_at < ?1 AND event_type <> ?2",
      rusqlite::params![to_sql_int(audit_before.get(), "occurred_at")?, RELOAD_REJECTED_EVENT],
    )?;
    tx.commit()?;
    self.connection.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
    Ok(PrunedRows {
      webhooks: u64::try_from(webhooks).unwrap_or(u64::MAX),
      audits: u64::try_from(audits).unwrap_or(u64::MAX),
    })
  }

  /// Outbox の行数を状態の列の値ごとに返す。
  pub fn outbox_counts(&self) -> Result<Vec<(String, u64)>, StoreError> {
    let mut statement = self.connection.prepare("SELECT status, count(*) FROM outbox_entries GROUP BY status")?;
    let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?;
    rows
      .map(|row| row.map_err(StoreError::from).map(|(status, count)| (status, u64::try_from(count).unwrap_or(0))))
      .collect()
  }

  /// 本番の起動時に、記録済みの Orca の Run と今の Run（`orca run-current`）を照合する（REV46-006）。
  /// 1 つの書き込みトランザクションで読み、`Recorded` のときだけ今の Run を書く。`Refused` は何も書かない。
  pub fn bind_orca_run(&mut self, current: &str) -> Result<OrcaRunBinding, StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let meta = read_meta(&tx)?;
    let binding = OrcaRunBinding::decide(meta.orca_run_id.as_deref(), current, meta.open_launches);
    if binding == OrcaRunBinding::Recorded {
      tx.execute("UPDATE scheduler_meta SET orca_run_id = ?1 WHERE id = 1", [current])?;
    }
    tx.commit()?;
    Ok(binding)
  }

  /// オフラインの回復（`worksteal acknowledge-orca-run`、REV47-001）。デーモンを止めた状態で、今の Run を受け入れる。
  /// 1 つの書き込みトランザクションで照合し、`Refused`（Run が違い、配送を始めた起動命令が残る）なら、その起動命令を
  /// `dead_letter` に移して 1 行ずつ監査行を書き、今の Run を記録する。`Recorded` は今の Run を記録するだけ、
  /// `Unchanged` は何も書かない（同じ Run の再試行は殺さない。何度走らせても同じ状態に収まる）。
  /// 照合の結果と、移した起動命令を返す。
  pub fn acknowledge_orca_run(
    &mut self,
    current: &str,
    at: TimestampSecs,
  ) -> Result<(OrcaRunBinding, Vec<AcknowledgedLaunch>), StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let meta = read_meta(&tx)?;
    let binding = OrcaRunBinding::decide(meta.orca_run_id.as_deref(), current, meta.open_launches);
    let mut acknowledged = Vec::new();
    if binding == OrcaRunBinding::Refused {
      let mut batch = CommitBatch::default();
      for (key, launch) in open_launches(&tx)? {
        batch.audits.push(acknowledgement_audit(&launch, meta.orca_run_id.as_deref(), current)?);
        batch.transitions.push(OutboxTransition {
          key,
          status: OutboxStatus::DeadLetter,
          attempts: launch.attempts,
          last_error: Some(ORCA_RUN_ACKNOWLEDGED.to_string()),
        });
        acknowledged.push(launch);
      }
      let (commit_seq, first_index) = batch_writer::side_position(&tx)?;
      batch_writer::write_batch(&tx, &batch, commit_seq, first_index, to_sql_int(at.get(), "occurred_at")?)?;
    }
    if binding != OrcaRunBinding::Unchanged {
      tx.execute("UPDATE scheduler_meta SET orca_run_id = ?1 WHERE id = 1", [current])?;
    }
    tx.commit()?;
    Ok((binding, acknowledged))
  }

  /// 再起動時に `RuntimeCore` へ戻す Shell 側の行を 1 つの読み取りトランザクションで読む。
  pub fn load_shell(&self) -> Result<ShellRecords, StoreError> {
    let tx = self.connection.unchecked_transaction()?;
    let records = shell_reader::read_shell(&tx)?;
    tx.finish()?;
    Ok(records)
  }

  fn write(&mut self, step: &PreparedStep, batch: &CommitBatch) -> Result<Vec<IdempotencyKey>, StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let commit_seq = step_writer::write_step(&tx, step)?;
    let at = to_sql_int(step.prepared_at().get(), "created_at")?;
    let skipped = batch_writer::write_batch(&tx, batch, commit_seq, 0, at)?;
    tx.commit()?;
    Ok(skipped)
  }
}

/// 親ディレクトリを所有者だけが読み書きできる権限（unix では 0700）で作る。
fn create_private_dir(dir: &Path) -> std::io::Result<()> {
  let mut builder = DirBuilder::new();
  builder.recursive(true);
  #[cfg(unix)]
  std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
  builder.create(dir)
}

fn configure(connection: &Connection, busy_timeout_ms: u32) -> Result<(), StoreError> {
  let mode: String = connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
  if !mode.eq_ignore_ascii_case("wal") {
    return Err(StoreError::WalUnavailable { mode });
  }
  for (pragma, value, expected) in [("synchronous", "FULL", 2), ("foreign_keys", "ON", 1), ("trusted_schema", "OFF", 0)]
  {
    connection.pragma_update(None, pragma, value)?;
    let actual: i64 = connection.pragma_query_value(None, pragma, |row| row.get(0))?;
    if actual != expected {
      return Err(StoreError::PragmaMismatch { pragma, expected, actual });
    }
  }
  connection.busy_timeout(Duration::from_millis(u64::from(busy_timeout_ms)))?;
  Ok(())
}

fn initialize(connection: &mut Connection) -> Result<(), StoreError> {
  let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
  tx.execute_batch(SCHEMA_DDL)?;
  tx.pragma_update(None, "application_id", APPLICATION_ID)?;
  tx.pragma_update(None, "user_version", USER_VERSION)?;
  tx.execute(
    "INSERT INTO scheduler_meta (id, next_epoch, global_paused, config_hash, commit_seq) VALUES (1, 1, 0, '', 0)",
    [],
  )?;
  tx.commit()?;
  Ok(())
}

/// 前の Run で配送を始めた起動命令の条件。`pending` は一度も配送していない（前の Run に冪等印 `ws-idem:` が無い）ので、
/// 新しい Run で配送しても二重起動にならず、数えない（REV47-001）。
const STARTED_LAUNCHES: &str =
  "effect_type IN ('SpawnWorker', 'ResumeWorker') AND status IN ('in_flight', 'failed_retry')";

/// `acknowledge-orca-run` が `dead_letter` に移した行の `last_error_code` と監査行の `event_type`。
const ORCA_RUN_ACKNOWLEDGED: &str = "OrcaRunAcknowledged";

/// 記録済みの Run と、配送を始めた未完了の起動命令（`SpawnWorker`・`ResumeWorker` の `in_flight`・`failed_retry`）の数。
pub(super) fn read_meta(connection: &Connection) -> Result<StoredMeta, StoreError> {
  let orca_run_id =
    connection.query_row("SELECT orca_run_id FROM scheduler_meta WHERE id = 1", [], |row| row.get(0))?;
  let open: i64 =
    connection
      .query_row(&format!("SELECT count(*) FROM outbox_entries WHERE {STARTED_LAUNCHES}"), [], |row| row.get(0))?;
  Ok(StoredMeta { orca_run_id, open_launches: u64::try_from(open).unwrap_or(0) })
}

type LaunchColumns = (String, Option<String>, Option<String>, Option<i64>, String, String, i64);

/// 配送を始めた未完了の起動命令を、確定の順に読む。
fn open_launches(connection: &Connection) -> Result<Vec<(IdempotencyKey, AcknowledgedLaunch)>, StoreError> {
  let mut statement = connection.prepare(&format!(
    "SELECT idempotency_key, repo_id, task_key, epoch, effect_type, status, attempt FROM outbox_entries
       WHERE {STARTED_LAUNCHES} ORDER BY commit_seq, effect_index"
  ))?;
  let rows = statement.query_map([], |row| {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?, row.get(6)?))
  })?;
  rows.collect::<Result<Vec<LaunchColumns>, _>>()?.into_iter().map(acknowledged_launch).collect()
}

fn acknowledged_launch(
  (key, repo, task, epoch, effect_type, status, attempt): LaunchColumns,
) -> Result<(IdempotencyKey, AcknowledgedLaunch), StoreError> {
  let key = IdempotencyKey::parse(&key).map_err(|_| corrupt("outbox_entries.idempotency_key", &key))?;
  let epoch = epoch.map(|epoch| from_sql_int(epoch, "outbox_entries.epoch")).transpose()?;
  let attempts = u32::try_from(attempt).map_err(|_| corrupt("outbox_entries.attempt", attempt))?;
  let launch = AcknowledgedLaunch { repo, task, epoch, effect_type, previous_status: status, attempts };
  Ok((key, launch))
}

/// 移した起動命令 1 行の監査行（Run の識別子と状態だけ。ペイロード・パスは書かない）。
fn acknowledgement_audit(
  launch: &AcknowledgedLaunch,
  previous_run: Option<&str>,
  current_run: &str,
) -> Result<AuditRecord, StoreError> {
  let repo = launch.repo.as_deref().map(|r| RepoId::parse(r).map_err(|_| corrupt("outbox_entries.repo_id", r)));
  let task = launch.task.as_deref().map(|t| TaskUlid::parse(t).map_err(|_| corrupt("outbox_entries.task_key", t)));
  Ok(AuditRecord {
    event_type: ORCA_RUN_ACKNOWLEDGED,
    repo: repo.transpose()?,
    task: task.transpose()?,
    epoch: launch.epoch,
    summary: json!({
      "effect_type": launch.effect_type,
      "from": launch.previous_status,
      "to": OutboxStatus::DeadLetter.column(),
      "attempts": launch.attempts,
      "previous_orca_run_id": previous_run,
      "orca_run_id": current_run,
    }),
  })
}

/// `sqlite_schema` の定義を、`SCHEMA_DDL` から作った空の DB の定義と比べる。
pub(super) fn verify_schema(connection: &Connection) -> Result<(), StoreError> {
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
