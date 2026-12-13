//! SQLite WAL ストアの接続・スキーマ初期化・保存・読込。

use std::fs::DirBuilder;
use std::path::Path;
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use serde_json::json;

use worksteal_domain::TimestampSecs;

use super::column_codec::{corrupt, from_sql_int, to_sql_int};
use super::confirm_not_started::apply_confirm;
use super::schema_ddl::{APPLICATION_ID, SCHEMA_DDL, USER_VERSION};
use super::stop_reconciliation::{StopReconciler, reconcile_open_stops};
use super::{
  AcknowledgedLaunch, AuditRecord, ConfirmNotStartedOutcome, OrcaRunBinding, PrunedRows, RELOAD_REJECTED_EVENT,
  StoredMeta,
};
use super::{
  CommitBatch, CommitReceipt, HydrationInput, PersistedStep, ShellRecords, StoreBinding, StoreError, batch_writer,
  shell_reader, state_reader, step_writer,
};
use crate::{
  DispatchRecord, IdempotencyKey, LaunchOrder, LaunchReconciliation, OutboxPayload, OutboxStatus, OutboxTransition,
  PreparedStep, RepoId, TaskUlid,
};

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
    let (mut connection, fresh) = open_verified(path, super::database_files::connect)?;
    configure(&connection, busy_timeout_ms)?;
    if fresh {
      initialize(&mut connection)?;
    }
    Ok(Self { connection, binding: StoreBinding::fresh() })
  }

  pub(crate) fn read_latest_owner(&self, repo: &RepoId, task: &TaskUlid) -> Result<Option<DispatchRecord>, StoreError> {
    shell_reader::latest_owner(&self.connection, repo, task)
  }

  /// 過去の世代も含め、対象の起動で dispatch を記録したか調べる。
  pub(crate) fn launch_confirmed(
    &self,
    repo: &crate::RepoId,
    task: &crate::TaskUlid,
    epoch: worksteal_domain::FencingEpoch,
  ) -> Result<bool, StoreError> {
    Ok(self.connection.query_row(
      "SELECT EXISTS(SELECT 1 FROM worker_dispatches WHERE repo_id = ?1 AND task_key = ?2 AND epoch = ?3 AND dispatch_id IS NOT NULL)",
      rusqlite::params![repo.as_str(), task.as_str(), to_sql_int(epoch.get(), "epoch")?],
      |row| row.get(0),
    )?)
  }

  pub(crate) fn interrupt_status(
    &self,
    key: &crate::IdempotencyKey,
  ) -> Result<Option<(String, Option<String>)>, StoreError> {
    use rusqlite::OptionalExtension;
    Ok(
      self
        .connection
        .query_row(
          "SELECT status, last_error_code FROM outbox_entries WHERE idempotency_key=?1 AND effect_type='InterruptWorker'",
          [key.as_str()],
          |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?,
    )
  }

  pub(crate) fn read_dead_letter_interrupt(
    &self,
    key: &crate::IdempotencyKey,
  ) -> Result<Option<crate::OutboxRecord>, StoreError> {
    shell_reader::dead_letter_interrupt(&self.connection, key)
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
    let side = CommitBatch { config_hash: None, ..batch.clone() };
    let skipped = batch_writer::write_side_batch(&tx, &side, at)?;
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
      "DELETE FROM webhook_dedup WHERE received_at < ?1 AND delivery_id NOT IN (SELECT delivery_id FROM webhook_refetch)",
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
      record_run(&tx, meta.orca_run_id.as_deref(), current)?;
    }
    tx.commit()?;
    Ok(binding)
  }

  /// 記録済みの Run と、未完了の起動命令・未処理の停止の数（読み取りだけ）。
  pub fn stored_meta(&self) -> Result<StoredMeta, StoreError> {
    read_meta(&self.connection)
  }

  /// 運用者が外部確認のうえ 1 件ずつ未起動を確定する（Issue #73 案 1a、冪等・監査ログ記録）。
  pub fn confirm_not_started(
    &mut self,
    key: &IdempotencyKey,
    at: TimestampSecs,
  ) -> Result<ConfirmNotStartedOutcome, StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let outcome = apply_confirm(&tx, key, at)?;
    tx.commit()?;
    Ok(outcome)
  }

  /// オフラインの回復（`worksteal acknowledge-orca-run`、REV47-001・Issue #73）。デーモンを止めた状態で、今の Run を受け入れる。
  /// Run が違えば配送ごとに旧担当の照合を求める。旧 Run の dispatch 不明の停止も、元の Run で停止の対象を特定する。
  /// 照合失敗は全件をロールバックし、同じ Run の再実行は書かない。
  pub fn acknowledge_orca_run(
    &mut self,
    (current, expected_hash): (&str, &str),
    at: TimestampSecs,
    mut reconcile: impl FnMut(Option<&str>, &LaunchOrder, &DispatchRecord) -> Result<LaunchReconciliation, StoreError>,
    reconcile_stop: &mut StopReconciler<'_>,
  ) -> Result<(OrcaRunBinding, Vec<AcknowledgedLaunch>), StoreError> {
    let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let meta = read_meta(&tx)?;
    let binding = OrcaRunBinding::decide(meta.orca_run_id.as_deref(), current, meta.open_launches);
    let mut acknowledged = Vec::new();
    if binding == OrcaRunBinding::Refused {
      let mut batch = CommitBatch::default();
      let hash: String = tx.query_row("SELECT config_hash FROM scheduler_meta WHERE id=1", [], |row| row.get(0))?;
      if (meta.open_launches > 0 || meta.open_interrupts > 0) && hash != expected_hash {
        return Err(StoreError::RecoveryHeld("recovery held: restore the configuration recorded by the daemon".into()));
      }
      acknowledged = reconcile_open_launches(&tx, (meta.orca_run_id.as_deref(), current), &mut batch, &mut reconcile)?;
      reconcile_open_stops(&tx, (meta.orca_run_id.as_deref(), current), &mut batch, reconcile_stop)?;
      batch_writer::write_side_batch(&tx, &batch, at)?;
    }
    if binding != OrcaRunBinding::Unchanged {
      record_run(&tx, meta.orca_run_id.as_deref(), current)?;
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

/// 読み取り専用の事前検査後、実際に使う接続でも同じスキーマを要求する。
fn open_verified(
  path: &Path,
  connect_writer: impl FnOnce(&Path, OpenFlags) -> Result<Connection, StoreError>,
) -> Result<(Connection, bool), StoreError> {
  let allow_empty = preflight(path)?;
  let connection = connect_writer(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
  verify_writer(path, connection, allow_empty)
}

fn preflight(path: &Path) -> Result<bool, StoreError> {
  // SQLite の CREATE に任せると、事前検査後に本体を失った組を新規作成してしまう。
  if super::database_files::create_missing(path)? {
    return Ok(true);
  }
  super::database_files::main_length(path)?;
  let reader = super::database_files::open_reader(path)?;
  check_database(&reader)
}

fn verify_writer(path: &Path, connection: Connection, allow_empty: bool) -> Result<(Connection, bool), StoreError> {
  // 事前検査後に差し替わった WAL も、拒否で接続を閉じるときに保全する。
  connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
  super::database_files::verify_open_file(&connection, path)?;
  let fresh = check_database(&connection)?;
  if fresh && !allow_empty {
    return Err(StoreError::SchemaMismatch);
  }
  connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
  Ok((connection, fresh))
}

/// 空なら初期化が必要。既存の識別情報と指紋は同じ読み取りスナップショットで判定する。
fn check_database(connection: &Connection) -> Result<bool, StoreError> {
  let tx = connection.unchecked_transaction()?;
  let application_id: i64 = tx.pragma_query_value(None, "application_id", |row| row.get(0))?;
  let user_version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
  let objects: i64 = tx.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;
  let fresh = match (application_id, user_version) {
    | (0, 0) if objects == 0 => true,
    | (APPLICATION_ID, USER_VERSION) => {
      verify_schema(&tx)?;
      false
    },
    | _ => return Err(StoreError::ForeignDatabase { application_id, user_version }),
  };
  tx.commit()?;
  Ok(fresh)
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

/// Run の変更と同じトランザクションで、未解決の停止が次回も元の Run を照合するようにする。
fn record_run(tx: &rusqlite::Transaction<'_>, previous: Option<&str>, current: &str) -> Result<(), StoreError> {
  tx.execute(
    "UPDATE outbox_entries SET payload_json=json_set(payload_json,'$.lookup_run',?1)
     WHERE effect_type IN ('SpawnWorker','ResumeWorker') AND json_extract(payload_json,'$.lookup_run') IS NULL
       AND EXISTS (SELECT 1 FROM worker_dispatches d WHERE d.repo_id=outbox_entries.repo_id
         AND d.task_key=outbox_entries.task_key AND d.epoch=outbox_entries.epoch AND d.dispatch_id IS NULL)",
    [previous],
  )?;
  let pending = tx.execute(
    "UPDATE outbox_entries SET payload_json=json_set(payload_json,'$.lookup_run',?1)
     WHERE effect_type='InterruptWorker' AND status IN ('pending','in_flight','failed_retry')
       AND json_extract(payload_json,'$.dispatch_id') IS NULL AND json_extract(payload_json,'$.lookup_run') IS NULL",
    [previous],
  )?;
  if pending > 0 && previous.is_none() {
    return Err(StoreError::RecoveryHeld("cannot resolve interrupt without the original Orca run".into()));
  }
  tx.execute("UPDATE scheduler_meta SET orca_run_id = ?1 WHERE id = 1", [current])?;
  Ok(())
}

/// 前の Run の配送を照合した監査行の種類。
const ORCA_RUN_ACKNOWLEDGED: &str = "OrcaRunAcknowledged";

/// 記録済みの Run と、未完了の起動命令・未処理の停止の数。
pub(super) fn read_meta(connection: &Connection) -> Result<StoredMeta, StoreError> {
  let (orca_run_id, open, stops, identified): (_, i64, i64, i64) = connection.query_row(
    &format!(
      "SELECT orca_run_id, (SELECT count(*) FROM outbox_entries WHERE {STARTED_LAUNCHES}),
              (SELECT count(*) FROM outbox_entries WHERE effect_type = 'InterruptWorker'
                 AND status IN ('pending','in_flight','failed_retry')
                 AND json_extract(payload_json,'$.dispatch_id') IS NULL),
              (SELECT count(*) FROM outbox_entries WHERE effect_type = 'InterruptWorker'
                 AND status IN ('pending','in_flight','failed_retry')
                 AND json_extract(payload_json,'$.dispatch_id') IS NOT NULL
                 AND json_extract(payload_json,'$.lookup_run') IS NOT NULL)
              FROM scheduler_meta WHERE id = 1"
    ),
    [],
    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
  )?;
  Ok(StoredMeta {
    orca_run_id,
    open_launches: u64::try_from(open).unwrap_or(0),
    open_interrupts: u64::try_from(stops).unwrap_or(0),
    identified_stops: u64::try_from(identified).unwrap_or(0),
  })
}

type LaunchColumns = (String, String, String, i64, String, String, i64, String, bool);

/// 配送を始めた未完了の起動命令を、確定の順に読む。
fn open_launches(connection: &Connection) -> Result<Vec<(LaunchOrder, AcknowledgedLaunch)>, StoreError> {
  let mut statement = connection.prepare(&format!(
    "SELECT idempotency_key, repo_id, task_key, epoch, effect_type, status, attempt, payload_json,
       (COALESCE(last_error_code IN ('OrcaRunExited','OrcaRunExitedDirect'),0) OR EXISTS (
          SELECT 1 FROM audit_events a WHERE a.repo_id=o.repo_id AND a.task_key=o.task_key AND a.epoch=o.epoch
            AND a.event_type='OrcaRunAcknowledged' AND json_extract(a.summary, '$.record_start_pending')=1
       )) FROM outbox_entries o WHERE {STARTED_LAUNCHES} ORDER BY commit_seq, effect_index"
  ))?;
  let rows = statement.query_map([], |row| {
    Ok((
      row.get(0)?,
      row.get(1)?,
      row.get(2)?,
      row.get(3)?,
      row.get(4)?,
      row.get(5)?,
      row.get(6)?,
      row.get(7)?,
      row.get(8)?,
    ))
  })?;
  rows.collect::<Result<Vec<LaunchColumns>, _>>()?.into_iter().map(acknowledged_launch).collect()
}

fn acknowledged_launch(
  (key, repo, task, epoch, effect_type, status, attempt, payload, record_start_pending): LaunchColumns,
) -> Result<(LaunchOrder, AcknowledgedLaunch), StoreError> {
  let key = IdempotencyKey::parse(&key).map_err(|_| corrupt("outbox_entries.idempotency_key", &key))?;
  let repo = RepoId::parse(&repo).map_err(|_| corrupt("outbox_entries.repo_id", repo))?;
  let epoch = from_sql_int(epoch, "outbox_entries.epoch")?;
  let OutboxPayload::Launch(order) = crate::outbox::decode_payload(&key, &repo, &payload)? else {
    return Err(StoreError::SchemaMismatch);
  };
  if epoch != order.launch.epoch.get()
    || task != order.launch.task.as_str()
    || (effect_type == "ResumeWorker") != order.launch.resume
  {
    return Err(StoreError::RecoveryHeld("open launch metadata does not match the payload".into()));
  }
  let attempts = u32::try_from(attempt).map_err(|_| corrupt("outbox_entries.attempt", attempt))?;
  let launch = AcknowledgedLaunch {
    repo: Some(repo.as_str().to_owned()),
    task: Some(task),
    epoch: Some(epoch),
    effect_type,
    previous_status: status,
    attempts,
    record_start_pending,
  };
  Ok((order, launch))
}

fn reconcile_open_launches(
  tx: &Connection,
  runs: (Option<&str>, &str),
  batch: &mut CommitBatch,
  reconcile: &mut impl FnMut(Option<&str>, &LaunchOrder, &DispatchRecord) -> Result<LaunchReconciliation, StoreError>,
) -> Result<Vec<AcknowledgedLaunch>, StoreError> {
  let mut acknowledged = Vec::new();
  for (order, mut launch) in open_launches(tx)? {
    let prior = shell_reader::previous_delivery(tx, &order.launch)?;
    let resolution =
      if launch.record_start_pending { verified_gate_receipt(&prior)? } else { reconcile(runs.0, &order, &prior)? };
    let key = order.launch.idempotency_key.clone();
    let had_dispatch = prior.dispatch.is_some();
    apply_reconciliation(batch, &mut launch, order, prior, resolution, runs)?;
    if launch.record_start_pending {
      tx.execute(
        "UPDATE outbox_entries SET last_error_code=
           CASE WHEN ?4 AND last_error_code IN (?2,?3) THEN ?3 ELSE 'OrcaRunExited' END WHERE idempotency_key=?1",
        rusqlite::params![
          key.as_str(),
          crate::OutboxRecord::DIRECT_GATE,
          crate::OutboxRecord::EXITED_DIRECT,
          had_dispatch
        ],
      )?;
    }
    acknowledged.push(launch);
  }
  Ok(acknowledged)
}

fn verified_gate_receipt(prior: &DispatchRecord) -> Result<LaunchReconciliation, StoreError> {
  let (Some(dispatch), Some(worktree)) = (prior.dispatch.clone(), prior.worktree.clone()) else {
    return Err(StoreError::RecoveryHeld("verified gate receipt lacks its dispatch or worktree".into()));
  };
  Ok(LaunchReconciliation::Exited { dispatch, worktree })
}

fn apply_reconciliation(
  batch: &mut CommitBatch,
  launch: &mut AcknowledgedLaunch,
  order: LaunchOrder,
  prior: DispatchRecord,
  resolution: LaunchReconciliation,
  runs: (Option<&str>, &str),
) -> Result<(), StoreError> {
  let (dispatch, worktree, reason) = match resolution {
    | LaunchReconciliation::NotStarted(tree) if prior.dispatch.is_none() => (None, tree, "OrcaRunNotStarted"),
    | LaunchReconciliation::Exited { dispatch, worktree } if prior.dispatch.as_ref().is_none_or(|d| d == &dispatch) => {
      (Some(dispatch), Some(worktree), "OrcaRunExited")
    },
    | _ => return Err(StoreError::RecoveryHeld("previous dispatch does not match Orca".into())),
  };
  if prior.worktree.is_some() && prior.worktree != worktree {
    return Err(StoreError::RecoveryHeld("previous worktree does not match the delivery".into()));
  }
  let record_only = dispatch.is_some() && order.record_start;
  batch.dispatches.push(DispatchRecord { dispatch, worktree, ..prior });
  batch.audits.push(acknowledgement_audit(launch, runs.0, runs.1, reason, record_only)?);
  if !record_only {
    batch.transitions.push(OutboxTransition {
      located_dispatch: None,
      key: order.launch.idempotency_key,
      status: OutboxStatus::DeadLetter,
      attempts: launch.attempts,
      last_error: Some(reason.into()),
    });
  }
  launch.record_start_pending = record_only;
  Ok(())
}

/// 移した起動命令 1 行の監査行（Run の識別子と状態だけ。ペイロード・パスは書かない）。
fn acknowledgement_audit(
  launch: &AcknowledgedLaunch,
  previous_run: Option<&str>,
  current_run: &str,
  resolution: &str,
  record_only: bool,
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
      "to": if record_only { &launch.previous_status } else { OutboxStatus::DeadLetter.column() },
      "resolution": resolution,
      "record_start_pending": record_only,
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

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn incomplete_pair_substituted_at_writer_open_is_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    drop(SqliteStore::open(&path, 1000).unwrap());
    let wal = dir.path().join("store.db-wal");
    let writer = Connection::open(&path).unwrap();
    writer.execute_batch("UPDATE scheduler_meta SET orca_run_id='run_swap'").unwrap();
    let bytes = std::fs::read(&wal).unwrap();
    assert!(bytes.len() > 32);
    drop(writer);
    for empty in [true, false] {
      let result = open_verified(&path, |path, flags| {
        assert_eq!(flags, OpenFlags::SQLITE_OPEN_READ_WRITE);
        std::fs::rename(path, dir.path().join("original.db")).unwrap();
        if empty {
          std::fs::write(path, []).unwrap();
        }
        std::fs::write(&wal, &bytes).unwrap();
        crate::storage::database_files::connect(path, flags)
      });
      assert!(matches!(result, Err(StoreError::IncompleteWal)), "{result:?}");
      assert_eq!(std::fs::metadata(&path).ok().map(|m| m.len()), empty.then_some(0));
      assert_eq!(std::fs::read(&wal).unwrap(), bytes);
      std::fs::remove_file(&wal).unwrap();
      std::fs::rename(dir.path().join("original.db"), &path).unwrap();
    }
  }

  #[test]
  fn dangling_symlink_without_wal_initializes_target_and_keeps_link() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let alias = dir.path().join("ws.db");
    let intermediate = nested.join("middle");
    let target = dir.path().join("state.db");
    symlink(&intermediate, &alias).unwrap();
    symlink("../state.db", &intermediate).unwrap();

    drop(SqliteStore::open(&alias, 1000).unwrap());

    assert_eq!(std::fs::read_link(&alias).unwrap(), intermediate);
    assert_eq!(std::fs::read_link(&intermediate).unwrap(), Path::new("../state.db"));
    let meta = std::fs::symlink_metadata(&target).unwrap();
    assert!(meta.is_file() && meta.len() > 0);
    crate::ReadOnlySnapshot::inspect(&alias).unwrap();
  }
}
