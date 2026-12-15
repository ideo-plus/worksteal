//! Shell ITF リプレイ用の決定論的な偽 Orca（同期点・模擬時計）と実 SQLite 環境。
//! 実時間の `sleep` は一切使用しない。

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use tempfile::TempDir;
use worksteal_domain::{GlobalHostBudget, OrcaWorkerStatus, Permille, TimestampSecs};
use worksteal_runtime::{
  AbsoluteProgram, AcknowledgedLaunch, ChildWorktreeLayout, DispatchId, EnvSnapshot, FakeClock, FakeGitHub,
  FakeGitWorktree, FakeHostBudget, FakeNotifier, HostBudgetSample, IdempotencyKey, LaunchReconciliation,
  LieutenantNotice, OrcaCaller, OrcaCliAdapter, OrcaPort, OrcaStatusPort, OrcaStatusSample, PortBundle, PortError,
  PortErrorKind, ReadOnlySnapshot, RepoDisplayNames, RepoId, RuntimeCore, RuntimeInput, SqliteStore, StartGateClient,
  StartGateVerdict, StartReceipt, StartupOutcome, StoreError, SyncDriver, TaskUlid, WorkerLaunch, WorkerLookup,
  WorktreePath,
};

use crate::expected_state::ShellKnowledge;
use crate::fault_injection::ShellFaultMode;

pub const ALPHA: &str = "acme/alpha";
const ALPHA_ORCA_REPO_ID: &str = "00000000-0000-4000-8000-000000000000";
const ALPHA_DISPLAY_NAME: &str = "alpha";
const SECRET_ENV: &str = "WORKSTEAL_WEBHOOK_SECRET";
const GATE_COMMAND: &str = "/usr/local/bin/claude-start-gate";
const EMPTY_LISTING: &str = r#"{"runId":"run_clock","count":0,"tasks":[]}"#;
const SYNC_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

/// バックグラウンド `SyncDriver::drive_until` からの同期イベント。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEvent {
  /// 偽 Orca FIFO からの到達通知（`task-list-entered` / `requested`）。
  Fifo(String),
  /// `OrcaCliAdapter::start_worker_until` が成功応答（dispatch ID）を返し、`record_start` 境界へ到達した。
  OutcomeReceived,
  /// バックグラウンドスレッドが正常終了または panic で終了した。
  ThreadExited,
}

/// `SyncPointOrcaPort::record_start` への継続コマンド。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordCmd {
  /// `record-start` を通常実行して SQLite 確定へ進める。
  Commit,
  /// `record-start` 失敗（`LaunchedUnrecorded`＝dispatch 保存済み・ゲート記録未完了）を再現する。
  FailGate,
  /// 外部成功応答（dispatchId）受信後、`RuntimeCore` へ結果を渡して SQLite へ保存する前にプロセス異常終了を再現する。
  AbortBeforeCore,
}

struct AbortBeforeCoreSignal;

struct ExitNotifier(Sender<SyncEvent>);

impl Drop for ExitNotifier {
  fn drop(&mut self) {
    let _ = self.0.send(SyncEvent::ThreadExited);
  }
}

struct SyncPointOrcaPort {
  inner: OrcaCliAdapter,
  events_tx: Sender<SyncEvent>,
  record_cmd_rx: Receiver<RecordCmd>,
  skip_stop_recheck_after_task_list: bool,
}

impl SyncPointOrcaPort {
  fn sync_record_start(
    &mut self,
    run: impl FnOnce(&mut OrcaCliAdapter) -> Result<(), PortError>,
  ) -> Result<(), PortError> {
    if self.skip_stop_recheck_after_task_list {
      return run(&mut self.inner);
    }
    let _ = self.events_tx.send(SyncEvent::OutcomeReceived);
    match self.record_cmd_rx.recv_timeout(SYNC_WAIT_TIMEOUT) {
      | Ok(RecordCmd::Commit) => run(&mut self.inner),
      | Ok(RecordCmd::FailGate) => {
        Err(PortError::new(PortErrorKind::Unavailable, "simulated gate failure after outcome"))
      },
      | Ok(RecordCmd::AbortBeforeCore) => std::panic::panic_any(AbortBeforeCoreSignal),
      | Err(_) => Err(PortError::new(PortErrorKind::Unavailable, "record_start sync channel closed")),
    }
  }
}

impl OrcaPort for SyncPointOrcaPort {
  fn check_start_gate(&mut self, repo: &RepoId) -> StartGateVerdict {
    self.inner.check_start_gate(repo)
  }

  fn record_start(&mut self, repo: &RepoId) -> Result<(), PortError> {
    self.sync_record_start(|inner| inner.record_start(repo))
  }

  fn record_start_for(&mut self, repo: &RepoId, orca_repo_id: &str) -> Result<(), PortError> {
    self.sync_record_start(|inner| inner.record_start_for(repo, orca_repo_id))
  }

  fn start_worker(&mut self, launch: &WorkerLaunch) -> Result<DispatchId, PortError> {
    self.inner.start_worker(launch)
  }

  fn validate_prepared(&self, launch: &WorkerLaunch, agent: &str) -> Result<(), PortError> {
    self.inner.validate_prepared(launch, agent)
  }

  fn start_authorized(
    &mut self,
    launch: &WorkerLaunch,
    agent: &str,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<Option<StartReceipt>, PortError> {
    if self.skip_stop_recheck_after_task_list {
      self.inner.start_authorized(launch, agent, &mut || false)
    } else {
      self.inner.start_authorized(launch, agent, stop)
    }
  }

  fn start_worker_until(
    &mut self,
    launch: &WorkerLaunch,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<Option<StartReceipt>, PortError> {
    if self.skip_stop_recheck_after_task_list {
      self.inner.start_worker_until(launch, &mut || false)
    } else {
      self.inner.start_worker_until(launch, stop)
    }
  }

  fn lookup_worker(
    &mut self,
    key: &IdempotencyKey,
    run: Option<&str>,
    stop: &mut dyn FnMut() -> bool,
  ) -> Result<WorkerLookup, PortError> {
    self.inner.lookup_worker(key, run, stop)
  }

  fn is_worker_exited(&mut self, dispatch: &DispatchId) -> Result<bool, PortError> {
    self.inner.is_worker_exited(dispatch)
  }

  fn stop_worker(&mut self, dispatch: &DispatchId) -> Result<(), PortError> {
    self.inner.stop_worker(dispatch)
  }
}

impl OrcaStatusPort for SyncPointOrcaPort {
  fn worker_status(&mut self, dispatch: &DispatchId) -> Result<OrcaStatusSample, PortError> {
    self.inner.worker_status(dispatch)
  }
}

/// 同一 `SyncDriver::drive_until` ラウンド内の `task-list` / `worker-start` / `record_start` を
/// 決定論的同期点で一時停止するハンドル（実時間 `sleep` 0・panic 時も期限付きで即時検知）。
pub struct InflightLaunchRound {
  pub generation: u64,
  stop_flag: Arc<AtomicBool>,
  pause_in: File,
  pause_out_unblock: File,
  events_rx: Receiver<SyncEvent>,
  record_cmd_tx: Sender<RecordCmd>,
  handle: Option<JoinHandle<InflightOutcome>>,
  reader_handle: Option<JoinHandle<()>>,
}

struct InflightOutcome {
  core: RuntimeCore<SqliteStore>,
  github: FakeGitHub,
  git: FakeGitWorktree,
  host: FakeHostBudget,
  notifier: FakeNotifier,
  result: Result<bool, String>,
}

impl InflightLaunchRound {
  /// 実行中の `SyncDriver::drive_until` へ停止要求を通知する（`stop()` が直ちに `true` を返す）。
  pub fn request_stop(&self) {
    self.stop_flag.store(true, Ordering::Release);
  }

  /// 偽 Orca の FIFO 同期点へ 1 行コマンドを送信する。
  pub fn send_fifo_cmd(&mut self, cmd: &str) -> Result<(), String> {
    writeln!(self.pause_in, "{cmd}").map_err(|e| format!("write pause-in ({cmd}): {e}"))?;
    self.pause_in.flush().map_err(|e| format!("flush pause-in ({cmd}): {e}"))
  }

  /// `SyncPointOrcaPort::record_start` へ継続コマンドを送る。
  pub fn send_record_cmd(&self, cmd: RecordCmd) -> Result<(), String> {
    self.record_cmd_tx.send(cmd).map_err(|e| format!("send record cmd ({cmd:?}): {e}"))
  }

  /// 期待する同期イベントを受信する。スレッド異常終了（panic 含む）やタイムアウト時は無期限待機せず即エラーを返す。
  pub fn wait_event(&self, expected: &SyncEvent) -> Result<(), String> {
    match self.events_rx.recv_timeout(SYNC_WAIT_TIMEOUT) {
      | Ok(ev) if &ev == expected => Ok(()),
      | Ok(SyncEvent::ThreadExited) => {
        Err(format!("background SyncDriver thread exited before expected event {expected:?}"))
      },
      | Ok(other) => Err(format!("expected sync event {expected:?}, got {other:?}")),
      | Err(err) => Err(format!("timed out waiting for sync event {expected:?}: {err}")),
    }
  }
}

impl Drop for InflightLaunchRound {
  fn drop(&mut self) {
    if let Some(handle) = self.handle.take() {
      self.stop_flag.store(true, Ordering::Release);
      let _ = writeln!(self.pause_in, "abort");
      let _ = writeln!(self.pause_in, "abort");
      let _ = self.pause_in.flush();
      let _ = self.record_cmd_tx.send(RecordCmd::FailGate);
      let _ = handle.join();
    }
    if let Some(reader) = self.reader_handle.take() {
      let _ = writeln!(self.pause_out_unblock, "__reader_stop__");
      let _ = self.pause_out_unblock.flush();
      let _ = reader.join();
    }
  }
}

/// 偽 Orca の履歴と実 SQLite の独立観測を行う Shell 環境。
pub struct FakeOrcaSyncEnv {
  pub dir: TempDir,
  pub core: Option<RuntimeCore<SqliteStore>>,
  pub github: FakeGitHub,
  pub git: FakeGitWorktree,
  pub host: FakeHostBudget,
  pub notifier: FakeNotifier,
  pub now: u64,
  pub current_run: String,
}

impl FakeOrcaSyncEnv {
  /// 一時 SQLite・設定 YAML・偽 Orca スクリプトを構築し、`StartupOutcome::boot` で起動して初期 Run を紐付ける。
  pub fn new() -> Result<Self, String> {
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir: {e}"))?;
    let db = dir.path().join("state").join("worksteal.db");
    let quoted_db = serde_json::to_string(&db.display().to_string()).map_err(|e| format!("quote sqlite_path: {e}"))?;
    let yaml = format!(
      "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\nstorage:\n  sqlite_path: {quoted_db}\nwebhook:\n  \
       secret_env: {SECRET_ENV}\norca:\n  start_gate_command: {GATE_COMMAND}\nrepositories:\n  - repo: {ALPHA}\n    \
       orca_repo_id: {ALPHA_ORCA_REPO_ID}\n    local_clone_path: /srv/repos/r0\n    lieutenant_bot: \
       lieutenant\n    max_workers: 1\n    allowed_agents: [claude]\n    allowed_models: [gemini-4-neon-medium]\n    \
       forbidden_models: [\"*high*\", \"*xhigh*\"]\n"
    );
    fs::write(dir.path().join("worksteal.yaml"), yaml).map_err(|e| format!("write config: {e}"))?;
    for (name, content) in [
      ("clock", "0\n"),
      ("dispatch-seq", "0\n"),
      ("calls", ""),
      ("starts", ""),
      ("start-requests", ""),
      ("issued-dispatches", ""),
      ("listing", EMPTY_LISTING),
      ("old-verdict", "unknown\n"),
    ] {
      fs::write(dir.path().join(name), content).map_err(|e| format!("write {name}: {e}"))?;
    }
    let root = WorktreePath::parse(&dir.path().join("worktrees")).map_err(|e| format!("worktree root: {e}"))?;
    let sample = HostBudgetSample {
      kern_num_files_ratio: Permille::new(100).map_err(|e| format!("permille: {e:?}"))?,
      active_lean_builds: 0,
      active_apalache_runs: 0,
    };
    let mut env = Self {
      dir,
      core: None,
      github: FakeGitHub::new(),
      git: FakeGitWorktree::new(root),
      host: FakeHostBudget::new(sample),
      notifier: FakeNotifier::new(),
      now: 1_000_000,
      current_run: "run_clock".to_string(),
    };
    let _ = env.boot_and_restart()?;
    env.core = None;
    let mut store = SqliteStore::open(&env.db_path(), 1000).map_err(|e| format!("open store for bind: {e:?}"))?;
    let _ = store.bind_orca_run("run_clock").map_err(|e| format!("bind_orca_run: {e:?}"))?;
    drop(store);
    let _ = env.boot_and_restart()?;
    Ok(env)
  }

  pub fn config_path(&self) -> PathBuf {
    self.dir.path().join("worksteal.yaml")
  }

  pub fn db_path(&self) -> PathBuf {
    self.dir.path().join("state").join("worksteal.db")
  }

  pub fn env_snapshot() -> EnvSnapshot {
    EnvSnapshot::from_names([SECRET_ENV])
  }

  pub fn healthy_budget() -> Result<GlobalHostBudget, String> {
    Ok(GlobalHostBudget {
      kern_num_files_ratio_permille: Permille::new(100).map_err(|e| format!("permille: {e:?}"))?,
      max_kern_num_files_permille: Permille::new(900).map_err(|e| format!("permille: {e:?}"))?,
      active_lean_builds: 0,
      max_lean_builds: 1,
      active_apalache_runs: 0,
      max_apalache_runs: 1,
    })
  }

  pub fn repo_id() -> Result<RepoId, String> {
    RepoId::parse(ALPHA).map_err(|e| format!("repo id: {e}"))
  }

  /// 模擬時計を進める（実時間 `sleep` なし）。
  pub fn advance_clock(&mut self, secs: u64) {
    self.now = self.now.saturating_add(secs);
  }

  /// 偽 Orca の模擬時計を読む。
  pub fn read_sim_clock(&self) -> Result<u64, String> {
    let text = fs::read_to_string(self.dir.path().join("clock")).map_err(|e| format!("read clock: {e}"))?;
    text.trim().parse::<u64>().map_err(|e| format!("parse clock: {e}"))
  }

  /// 偽 Orca の模擬時計を 0 にリセットする。
  pub fn reset_sim_clock(&self) -> Result<(), String> {
    fs::write(self.dir.path().join("clock"), "0\n").map_err(|e| format!("reset clock: {e}"))
  }

  /// 偽 Orca の呼び出しログ（`calls`）を読む。
  pub fn read_calls(&self) -> Result<String, String> {
    fs::read_to_string(self.dir.path().join("calls")).map_err(|e| format!("read calls: {e}"))
  }

  /// 同期点フラグファイルを書く／消す。
  pub fn set_flag(&self, name: &str, enabled: bool) -> Result<(), String> {
    let path = self.dir.path().join(name);
    if enabled {
      fs::write(path, "").map_err(|e| format!("set flag {name}: {e}"))
    } else if path.exists() {
      fs::remove_file(path).map_err(|e| format!("clear flag {name}: {e}"))
    } else {
      Ok(())
    }
  }

  /// 偽 Orca の旧 Run `worker-show` 応答（`unknown` / `live` / `exited`）を設定する。
  pub fn set_old_worker_verdict(&self, verdict: &str) -> Result<(), String> {
    fs::write(self.dir.path().join("old-verdict"), format!("{verdict}\n"))
      .map_err(|e| format!("write old-verdict: {e}"))
  }

  /// 通常経路と同じ `dispatch-seq` 採番で一意の `ctx_clock_<seq>` を発行し、`issued-dispatches` と
  /// `latest-dispatch` に記録する（既に当該マーカーへ発行済みなら既存 ID を返す）。
  pub fn allocate_dispatch_id(&self, marker: &str) -> Result<String, String> {
    let existing = self.read_issued_dispatches()?;
    if let Some(did) = existing.get(marker) {
      fs::write(self.dir.path().join("latest-dispatch"), format!("{did}\n"))
        .map_err(|e| format!("write latest-dispatch: {e}"))?;
      return Ok(did.clone());
    }
    let seq_path = self.dir.path().join("dispatch-seq");
    let current =
      fs::read_to_string(&seq_path).map_err(|e| format!("read dispatch-seq: {e}"))?.trim().parse::<u64>().unwrap_or(0);
    let next = current.saturating_add(1);
    fs::write(&seq_path, format!("{next}\n")).map_err(|e| format!("write dispatch-seq: {e}"))?;
    let did = format!("ctx_clock_{next}");
    let issued_path = self.dir.path().join("issued-dispatches");
    let mut text = fs::read_to_string(&issued_path).map_err(|e| format!("read issued-dispatches: {e}"))?;
    text.push_str(&format!("{did}\t{marker}\n"));
    fs::write(&issued_path, text).map_err(|e| format!("write issued-dispatches: {e}"))?;
    fs::write(self.dir.path().join("latest-dispatch"), format!("{did}\n"))
      .map_err(|e| format!("write latest-dispatch: {e}"))?;
    Ok(did)
  }

  /// 実 `OrcaCliAdapter::reconcile_worker` および `OrcaPort` を通じて旧 Run の照合結果を観測する。
  pub fn reconcile_old_run_via_adapter(&self, key: &IdempotencyKey) -> Result<ShellKnowledge, String> {
    let fake = write_fake_orca_script(self.dir.path())?;
    let caller = OrcaCaller::new(fake, "test", Vec::new())
      .map_err(|e| format!("caller: {e:?}"))?
      .with_run(&self.current_run)
      .map_err(|e| format!("run: {e:?}"))?;
    match OrcaCliAdapter::reconcile_worker(&caller, key, None) {
      | Ok(None) => Ok(ShellKnowledge::NotStarted),
      | Ok(Some(_)) => Ok(ShellKnowledge::Exited),
      | Err(_) => {
        let mut adapter = build_clocked_orca(self.dir.path(), &self.current_run)?;
        let Ok(WorkerLookup::Found(dispatch)) = adapter.lookup_worker(key, Some(&self.current_run), &mut || false)
        else {
          return Ok(ShellKnowledge::Unknown);
        };
        match adapter.worker_status(&dispatch) {
          | Ok(OrcaStatusSample::Known(OrcaWorkerStatus::Working | OrcaWorkerStatus::Idle)) => {
            Ok(ShellKnowledge::Alive)
          },
          | _ => Ok(ShellKnowledge::Unknown),
        }
      },
    }
  }

  /// 実 `SqliteStore::confirm_not_started` を実行して対象キーを未起動確認済みへ進める（Issue #73 案 1a）。
  pub fn confirm_not_started_via_store(&mut self, key: &IdempotencyKey) -> Result<(), String> {
    self.core = None;
    let mut store = SqliteStore::open(&self.db_path(), 1000).map_err(|e| format!("open sqlite: {e:?}"))?;
    let _ = store
      .confirm_not_started(key, TimestampSecs::new(self.now))
      .map_err(|e| format!("confirm_not_started failed: {e:?}"))?;
    Ok(())
  }

  /// 実 `SqliteStore::acknowledge_orca_run` と `OrcaCliAdapter::reconcile_worker` を通じて旧 Run を受け入れる。
  /// 旧担当の不在・終了が確認できない場合、実ランタイム自身が `StoreError::RecoveryHeld` で拒否する。
  pub fn acknowledge_old_run_via_store(&mut self, next_run: &str) -> Result<Vec<AcknowledgedLaunch>, String> {
    self.core = None;
    let fake = write_fake_orca_script(self.dir.path())?;
    let base_caller = OrcaCaller::new(fake, "test", Vec::new()).map_err(|e| format!("caller: {e:?}"))?;
    let mut store = SqliteStore::open(&self.db_path(), 1000).map_err(|e| format!("open sqlite: {e:?}"))?;
    let hash = store.load_shell().map_err(|e| format!("load_shell: {e:?}"))?.config_hash;
    let tree_root = WorktreePath::parse(&self.dir.path().join("worktrees")).map_err(|e| format!("tree: {e}"))?;
    let layout = ChildWorktreeLayout::new(tree_root.clone(), tree_root, "ws").map_err(|e| format!("layout: {e:?}"))?;
    let (_, acknowledged) = store
      .acknowledge_orca_run(
        (next_run, &hash),
        TimestampSecs::new(self.now),
        |previous, order, prior| {
          let old_run = previous.ok_or_else(|| StoreError::RecoveryHeld("previous run is unknown".into()))?;
          let old_caller = base_caller
            .clone()
            .with_run(old_run)
            .map_err(|e| StoreError::RecoveryHeld(format!("invalid previous run: {e:?}")))?;
          let dispatch =
            OrcaCliAdapter::reconcile_worker(&old_caller, &order.launch.idempotency_key, prior.dispatch.as_ref())
              .map_err(|e| StoreError::RecoveryHeld(format!("old run reconciliation refused: {e:?}")))?;
          let worktree =
            prior.worktree.clone().or_else(|| layout.child_path(&order.launch.task, order.launch.epoch).ok());
          match dispatch {
            | None => Ok(LaunchReconciliation::NotStarted(worktree)),
            | Some(dispatch) => {
              let worktree =
                worktree.ok_or_else(|| StoreError::RecoveryHeld("exited launch missing prior worktree".into()))?;
              Ok(LaunchReconciliation::Exited { dispatch, worktree })
            },
          }
        },
        &mut |_, _, _| Ok(worksteal_runtime::StopReconciliation::Absent),
      )
      .map_err(|e| format!("acknowledge_orca_run failed: {e:?}"))?;
    self.current_run = next_run.to_string();
    Ok(acknowledged)
  }

  /// 偽 Orca の `task-list` 照合結果に冪等印を書き込む。
  pub fn write_listing_marker(&self, key: &IdempotencyKey) -> Result<(), String> {
    let marker = OrcaCliAdapter::idempotency_marker(key);
    let body = json!({
      "runId": self.current_run,
      "count": 1,
      "tasks": [{"id": "old", "title": marker}],
    })
    .to_string();
    fs::write(self.dir.path().join("listing"), body).map_err(|e| format!("write listing: {e}"))
  }

  /// 同じ設定と SQLite から再起動する（`Restarted` 入力を流す）。
  pub fn boot_and_restart(&mut self) -> Result<bool, String> {
    self.boot_and_restart_until(None)
  }

  /// 同じ設定と SQLite から再起動し、必要なら模擬時計の同期点で停止する。戻り値は `report.interrupted`。
  pub fn boot_and_restart_until(&mut self, stop_at_sim_secs: Option<u64>) -> Result<bool, String> {
    self.core = None;
    let core = StartupOutcome::boot(&self.config_path(), &Self::env_snapshot(), Self::healthy_budget()?)
      .map_err(|e| format!("boot: {e:?}"))?;
    self.core = Some(core);
    self.drive(RuntimeInput::Restarted, stop_at_sim_secs)
  }

  /// `SyncDriver::drive_until` をバックグラウンドスレッドで起動し、指定の同期点（`task-list-entered`
  /// または `requested`）まで進めて一時停止する。
  pub fn start_inflight_launch(
    &mut self,
    generation: u64,
    input: RuntimeInput,
    pause_task_list: bool,
    fault: ShellFaultMode,
  ) -> Result<InflightLaunchRound, String> {
    // FIFO の変更やリーダースレッド起動より前に、RuntimeCore 起動有無と全準備を完了する。
    if self.core.is_none() {
      return Err("RuntimeCore is not booted".to_string());
    }
    let dummy_root = WorktreePath::parse(&self.dir.path().join("worktrees")).map_err(|e| format!("tree: {e}"))?;
    let dummy_sample = HostBudgetSample {
      kern_num_files_ratio: Permille::new(100).map_err(|e| format!("permille: {e:?}"))?,
      active_lean_builds: 0,
      active_apalache_runs: 0,
    };
    let in_path = self.dir.path().join("pause-in");
    let out_path = self.dir.path().join("pause-out");
    for path in [&in_path, &out_path] {
      if path.exists() {
        fs::remove_file(path).map_err(|e| format!("remove old fifo: {e}"))?;
      }
    }
    let status =
      Command::new("mkfifo").arg(&in_path).arg(&out_path).status().map_err(|e| format!("run mkfifo: {e}"))?;
    if !status.success() {
      return Err(format!("mkfifo failed with status {status}"));
    }
    let pause_in =
      OpenOptions::new().read(true).write(true).open(&in_path).map_err(|e| format!("open pause-in: {e}"))?;
    let pause_out_file =
      OpenOptions::new().read(true).write(true).open(&out_path).map_err(|e| format!("open pause-out: {e}"))?;
    let pause_out_unblock = pause_out_file.try_clone().map_err(|e| format!("clone pause-out: {e}"))?;

    self.set_flag("pause-task-list", pause_task_list)?;
    self.set_flag("pause-worker-start", true)?;

    // これ以降は失敗経路がないため、リーダースレッドと SyncDriver スレッドが確実に InflightLaunchRound に所有される。
    let mut core = self.core.take().ok_or_else(|| "RuntimeCore is not booted".to_string())?;
    let (events_tx, events_rx) = mpsc::channel();
    let (record_cmd_tx, record_cmd_rx) = mpsc::channel();
    let reader_tx = events_tx.clone();
    let reader_handle = thread::spawn(move || {
      let mut reader = BufReader::new(pause_out_file);
      let mut line = String::new();
      while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
        let token = line.trim().to_string();
        line.clear();
        if token == "__reader_stop__" {
          break;
        }
        if !token.is_empty() && reader_tx.send(SyncEvent::Fifo(token)).is_err() {
          break;
        }
      }
    });

    let mut github = std::mem::replace(&mut self.github, FakeGitHub::new());
    let mut git = std::mem::replace(&mut self.git, FakeGitWorktree::new(dummy_root));
    let mut host = std::mem::replace(&mut self.host, FakeHostBudget::new(dummy_sample));
    let mut notifier = std::mem::replace(&mut self.notifier, FakeNotifier::new());

    let root = self.dir.path().to_path_buf();
    let config_path = self.config_path();
    let run_id = self.current_run.clone();
    let now = self.now;
    let stop_flag = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop_flag);
    let skip_recheck = fault == ShellFaultMode::SkipStopRecheckAfterTaskList;

    let handle = thread::spawn(move || {
      // panic 時も Drop が確実に発火して ThreadExited を通知し、読み手が無期限停止しないようにする。
      let _exit_guard = ExitNotifier(events_tx.clone());
      let result = match build_clocked_orca(&root, &run_id) {
        | Ok(inner) => {
          let mut orca =
            SyncPointOrcaPort { inner, events_tx, record_cmd_rx, skip_stop_recheck_after_task_list: skip_recheck };
          let driver = SyncDriver::new(config_path, Self::env_snapshot());
          let mut ports = PortBundle {
            github: &mut github,
            orca: &mut orca,
            git: &mut git,
            host: &mut host,
            notifier: &mut notifier,
          };
          let clock = FakeClock::new(TimestampSecs::new(now));
          let drive_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if skip_recheck {
              driver.drive(&mut core, &mut ports, &clock, input)
            } else {
              driver.drive_until(&mut core, &mut ports, &clock, input, &mut || thread_stop.load(Ordering::Acquire))
            }
          }));
          match drive_res {
            | Ok(report) => {
              if let Some(fatal) = report.fatal {
                Err(format!("fatal runtime error: {fatal:?}"))
              } else {
                Ok(report.interrupted)
              }
            },
            | Err(payload) if payload.is::<AbortBeforeCoreSignal>() => Ok(false),
            | Err(payload) => std::panic::resume_unwind(payload),
          }
        },
        | Err(err) => Err(err),
      };
      InflightOutcome { core, github, git, host, notifier, result }
    });

    let round = InflightLaunchRound {
      generation,
      stop_flag,
      pause_in,
      pause_out_unblock,
      events_rx,
      record_cmd_tx,
      handle: Some(handle),
      reader_handle: Some(reader_handle),
    };
    let expected = if pause_task_list { "task-list-entered" } else { "requested" };
    if let Err(err) = round.wait_event(&SyncEvent::Fifo(expected.to_string())) {
      let thread_res = self.restore_inflight(round);
      let calls = self.read_calls().unwrap_or_default();
      return Err(format!("{err}; thread_result={thread_res:?}; calls={calls:?}"));
    }
    Ok(round)
  }

  /// 一時停止中の `InflightLaunchRound` へ FIFO コマンドを送り、同一 `drive_until` ラウンドを完了して状態を復元する。
  pub fn finish_inflight_via_fifo(&mut self, mut round: InflightLaunchRound, cmd: &str) -> Result<bool, String> {
    round.send_fifo_cmd(cmd)?;
    self.restore_inflight(round)
  }

  /// `record_start` 境界で一時停止中の `InflightLaunchRound` へ `RecordCmd` を送り、ラウンドを完了して状態を復元する。
  pub fn finish_inflight_via_record(&mut self, round: InflightLaunchRound, cmd: RecordCmd) -> Result<bool, String> {
    round.send_record_cmd(cmd)?;
    self.restore_inflight(round)
  }

  fn restore_inflight(&mut self, mut round: InflightLaunchRound) -> Result<bool, String> {
    let outcome = round
      .handle
      .take()
      .ok_or_else(|| "inflight round already joined".to_string())?
      .join()
      .map_err(|_| "inflight SyncDriver thread panicked".to_string())?;
    if let Some(reader) = round.reader_handle.take() {
      let _ = writeln!(round.pause_out_unblock, "__reader_stop__");
      let _ = round.pause_out_unblock.flush();
      let _ = reader.join();
    }
    self.core = Some(outcome.core);
    self.github = outcome.github;
    self.git = outcome.git;
    self.host = outcome.host;
    self.notifier = outcome.notifier;
    self.set_flag("pause-task-list", false)?;
    self.set_flag("pause-worker-start", false)?;
    outcome.result
  }

  /// `SyncDriver` で入力を 1 ラウンド実行し、`report.interrupted` を返す。
  pub fn drive(&mut self, input: RuntimeInput, stop_at_sim_secs: Option<u64>) -> Result<bool, String> {
    let mut orca = build_clocked_orca(self.dir.path(), &self.current_run)?;
    let driver = SyncDriver::new(self.config_path(), Self::env_snapshot());
    let mut ports = PortBundle {
      github: &mut self.github,
      orca: &mut orca,
      git: &mut self.git,
      host: &mut self.host,
      notifier: &mut self.notifier,
    };
    let clock = FakeClock::new(TimestampSecs::new(self.now));
    let core = self.core.as_mut().ok_or_else(|| "RuntimeCore is not booted".to_string())?;
    let report = match stop_at_sim_secs {
      | Some(target) => {
        let clock_path = self.dir.path().join("clock");
        driver.drive_until(core, &mut ports, &clock, input, &mut || {
          fs::read_to_string(&clock_path)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .is_some_and(|secs| secs >= target)
        })
      },
      | None => driver.drive(core, &mut ports, &clock, input),
    };
    if let Some(fatal) = report.fatal {
      return Err(format!("fatal runtime error: {fatal:?}"));
    }
    Ok(report.interrupted)
  }

  /// 偽 Orca の履歴から、世代別の起動要求回数・実起動回数・未登録マーカー要求数を独立に読み取る。
  pub fn read_orca_history(&self, gen_to_marker: &BTreeMap<u64, String>) -> Result<OrcaHistory, String> {
    let req_text =
      fs::read_to_string(self.dir.path().join("start-requests")).map_err(|e| format!("read start-requests: {e}"))?;
    let start_text = fs::read_to_string(self.dir.path().join("starts")).map_err(|e| format!("read starts: {e}"))?;
    let mut requests = BTreeMap::from([(1_u64, 0_u64), (2_u64, 0_u64)]);
    let mut actual_starts = BTreeMap::from([(1_u64, 0_u64), (2_u64, 0_u64)]);
    let mut unregistered_requests = 0_u64;
    for line in req_text.lines().filter(|l| !l.is_empty()) {
      if let Some(generation) = match_gen_by_marker(line, gen_to_marker) {
        *requests.entry(generation).or_insert(0) += 1;
      } else {
        unregistered_requests += 1;
      }
    }
    for line in start_text.lines().filter(|l| !l.is_empty()) {
      if let Some(generation) = match_gen_by_marker(line, gen_to_marker) {
        *actual_starts.entry(generation).or_insert(0) += 1;
      }
    }
    Ok(OrcaHistory { requests, actual_starts, unregistered_requests })
  }

  /// 偽 Orca が実際に発行した `dispatch_id` の履歴（`marker -> dispatch_id`）を独立に読み取る。
  pub fn read_issued_dispatches(&self) -> Result<BTreeMap<String, String>, String> {
    let text = fs::read_to_string(self.dir.path().join("issued-dispatches"))
      .map_err(|e| format!("read issued-dispatches: {e}"))?;
    let mut out = BTreeMap::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
      if let Some((dispatch_id, marker)) = line.split_once('\t') {
        out.insert(marker.to_string(), dispatch_id.to_string());
      }
    }
    Ok(out)
  }

  /// 実 SQLite を読み取り専用で再オープンし、全 dispatch 行＋outbox 行＋旧 Run 承認有無を独立に読み取る。
  /// 対応する `worker_dispatches` 行が存在しない `delivered` の `SpawnWorker` outbox 行は読み取りエラーとする。
  pub fn read_sqlite_committed(&self, task: &TaskUlid) -> Result<Vec<SqliteDispatchRow>, String> {
    let _ = ReadOnlySnapshot::load(&self.db_path()).map_err(|e| format!("ReadOnlySnapshot::load: {e:?}"))?;
    let db = Connection::open_with_flags(self.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
      .map_err(|e| format!("open sqlite ro: {e}"))?;
    let orphan: Option<(i64, String)> = db
      .query_row(
        "SELECT o.epoch, o.idempotency_key
         FROM outbox_entries o
         WHERE o.repo_id = ?1
           AND o.task_key = ?2
           AND o.effect_type = 'SpawnWorker'
           AND o.status = 'delivered'
           AND NOT EXISTS (
             SELECT 1 FROM worker_dispatches d
             WHERE d.repo_id = o.repo_id AND d.task_key = o.task_key AND d.epoch = o.epoch
           )
         LIMIT 1",
        rusqlite::params![ALPHA, task.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
      )
      .map_or_else(
        |err| {
          if matches!(err, rusqlite::Error::QueryReturnedNoRows) {
            Ok(None)
          } else {
            Err(format!("orphan check: {err}"))
          }
        },
        |hit| Ok(Some(hit)),
      )?;
    if let Some((epoch, key)) = orphan {
      return Err(format!(
        "delivered SpawnWorker outbox row (epoch={epoch}, key={key}) has no matching worker_dispatches row"
      ));
    }
    let mut stmt = db
      .prepare(
        "SELECT d.epoch, d.dispatch_id, o.idempotency_key, o.status, o.last_error_code,
                EXISTS (
                  SELECT 1 FROM audit_events a
                  WHERE a.event_type = 'OrcaRunAcknowledged'
                    AND a.repo_id = d.repo_id
                    AND a.task_key = d.task_key
                    AND a.epoch = d.epoch
                ) AS acked,
                COALESCE(o.attempt, 0) AS attempts
         FROM worker_dispatches d
         LEFT JOIN outbox_entries o
           ON o.repo_id = d.repo_id AND o.task_key = d.task_key AND o.epoch = d.epoch AND o.effect_type = 'SpawnWorker'
         WHERE d.repo_id = ?1 AND d.task_key = ?2
         ORDER BY d.epoch ASC",
      )
      .map_err(|e| format!("prepare sqlite: {e}"))?;
    let rows = stmt
      .query_map(rusqlite::params![ALPHA, task.as_str()], |row| {
        let raw_epoch = row.get::<_, i64>(0)?;
        let epoch = u64::try_from(raw_epoch).unwrap_or(0);
        let acked: i64 = row.get(5)?;
        let raw_attempts: i64 = row.get(6)?;
        Ok(SqliteDispatchRow {
          epoch,
          dispatch_id: row.get(1)?,
          idempotency_key: row.get(2)?,
          outbox_status: row.get(3)?,
          last_error_code: row.get(4)?,
          acknowledged_old_run: acked != 0,
          attempts: u64::try_from(raw_attempts).unwrap_or(0),
        })
      })
      .map_err(|e| format!("query sqlite: {e}"))?
      .collect::<Result<Vec<_>, _>>()
      .map_err(|e| format!("collect sqlite: {e}"))?;
    Ok(rows)
  }

  /// 実 SQLite から運用者未起動確認および `stop_unknown` 関連の状態を独立に実測する。
  pub fn read_sqlite_shell_flags(&self, task: &TaskUlid) -> Result<SqliteShellFlags, String> {
    let db = Connection::open_with_flags(self.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
      .map_err(|e| format!("open sqlite ro: {e}"))?;
    let (confirmed, active, exited, notice_count): (i64, i64, i64, i64) = db
      .query_row(
        "SELECT
           (EXISTS (
              SELECT 1 FROM outbox_entries
              WHERE repo_id = ?1 AND task_key = ?2
                AND status = 'dead_letter'
                AND last_error_code = 'operator_confirmed_not_started'
            ) AND EXISTS (
              SELECT 1 FROM audit_events
              WHERE repo_id = ?1 AND task_key = ?2
                AND event_type = 'OperatorConfirmedNotStarted'
            )),
           EXISTS (
             SELECT 1 FROM outbox_entries
             WHERE repo_id = ?1 AND task_key = ?2
               AND effect_type = 'InterruptWorker'
               AND status IN ('in_flight', 'failed_retry')
               AND last_error_code = 'StopUnknown'
           ),
           (EXISTS (
              SELECT 1 FROM outbox_entries
              WHERE repo_id = ?1 AND task_key = ?2
                AND effect_type = 'InterruptWorker'
                AND status = 'delivered'
            ) AND EXISTS (
              SELECT 1 FROM audit_events
              WHERE repo_id = ?1 AND task_key = ?2
                AND event_type = 'StopUnknownEntered'
            )),
           (SELECT COUNT(*) FROM outbox_entries
            WHERE repo_id = ?1 AND task_key = ?2
              AND effect_type = 'NotifyLieutenant'
              AND idempotency_key LIKE 'stop-unconfirmed:%'
              AND status = 'delivered')",
        rusqlite::params![ALPHA, task.as_str()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
      )
      .map_err(|e| format!("query shell flags: {e}"))?;
    Ok(SqliteShellFlags {
      operator_confirmed_not_started: confirmed != 0,
      stop_unknown_active: active != 0,
      stop_confirmed_exited: exited != 0,
      stop_unconfirmed_delivered_count: usize::try_from(notice_count).unwrap_or(0),
    })
  }

  /// 担当 Orca Bot モックへ実配送された `StopUnconfirmed` 通知の件数を返す。
  pub fn stop_unconfirmed_notice_count(&self) -> usize {
    self.notifier.delivered().iter().filter(|m| matches!(m.body, LieutenantNotice::StopUnconfirmed { .. })).count()
  }
}

/// 実 SQLite から独立実測した運用者確認・`stop_unknown` フラグ。
#[derive(Debug, Clone, Copy, Default)]
pub struct SqliteShellFlags {
  pub operator_confirmed_not_started: bool,
  pub stop_unknown_active: bool,
  pub stop_confirmed_exited: bool,
  pub stop_unconfirmed_delivered_count: usize,
}

/// 偽 Orca の履歴集計。
#[derive(Debug, Clone)]
pub struct OrcaHistory {
  pub requests: BTreeMap<u64, u64>,
  pub actual_starts: BTreeMap<u64, u64>,
  pub unregistered_requests: u64,
}

/// 実 SQLite の `worker_dispatches` + `outbox_entries` 行。
#[derive(Debug, Clone)]
pub struct SqliteDispatchRow {
  pub epoch: u64,
  pub dispatch_id: Option<String>,
  pub idempotency_key: Option<String>,
  pub outbox_status: Option<String>,
  pub last_error_code: Option<String>,
  pub acknowledged_old_run: bool,
  pub attempts: u64,
}

fn match_gen_by_marker(line: &str, gen_to_marker: &BTreeMap<u64, String>) -> Option<u64> {
  for (generation, marker) in gen_to_marker {
    if line.contains(marker) {
      return Some(*generation);
    }
  }
  None
}

fn posix_single_quote(raw: &str) -> String {
  format!("'{}'", raw.replace('\'', "'\"'\"'"))
}

fn build_clocked_orca(root: &Path, run_id: &str) -> Result<OrcaCliAdapter, String> {
  let fake = write_fake_orca_script(root)?;
  let caller = OrcaCaller::new(fake.clone(), "test", Vec::new())
    .map_err(|e| format!("caller: {e:?}"))?
    .with_run(run_id)
    .map_err(|e| format!("run: {e:?}"))?;
  let names = RepoDisplayNames::parse(&json!({
    "repos": [{"id": ALPHA_ORCA_REPO_ID, "displayName": ALPHA_DISPLAY_NAME}]
  }))
  .map_err(|e| format!("repos: {e:?}"))?;
  let gate = StartGateClient::new(fake, Vec::new())
    .with_repo(FakeOrcaSyncEnv::repo_id()?, ALPHA_ORCA_REPO_ID, &names)
    .with_display_names(names);
  let tree = WorktreePath::parse(&root.join("worktrees")).map_err(|e| format!("tree: {e}"))?;
  let layout = ChildWorktreeLayout::new(tree.clone(), tree, "ws").map_err(|e| format!("layout: {e:?}"))?;
  let adapter = OrcaCliAdapter::new(caller, gate, "claude")
    .map_err(|e| format!("adapter: {e:?}"))?
    .with_repo(FakeOrcaSyncEnv::repo_id()?, layout);
  Ok(adapter)
}

fn write_fake_orca_script(root: &Path) -> Result<AbsoluteProgram, String> {
  let quoted_root = posix_single_quote(&root.display().to_string());
  let script = r#"#!/bin/sh
cd @QUOTED_ROOT@ || exit 1
case "$1:$2" in
  check:*) echo 'OK: 0/8'; exit 0 ;;
  orchestration:task-list)
    if [ -f pause-task-list ] && [ -p pause-in ] && [ -p pause-out ]; then
      rm -f pause-task-list
      printf 'task-list-entered\n' > pause-out
      read -r tl_cmd < pause-in || tl_cmd=abort
      if [ "$tl_cmd" = abort ]; then
        exit 1
      fi
    fi
    if [ -f old-run-unreconciled ]; then
      echo list-unavailable >> calls
      exit 1
    fi
    req_run="run_clock"
    for arg do
      case "$arg" in
        --run=*) req_run="${arg#--run=}" ;;
      esac
    done
    verb=list; seconds=59
    result="{\"runId\":\"$req_run\",\"count\":0,\"tasks\":[]}"
    if [ -f marked ] && [ ! -f hidden ] && [ -s listing ]; then
      result=$(cat listing)
    fi
    ;;
  orchestration:worker-show)
    verb=show; seconds=1
    verdict=$(tr -d '\n' < old-verdict)
    case "$verdict" in
      live)
        result='{"projection":{"stage":{"activity":"working","worker":"running"},"liveness":{"verdict":"live"}}}'
        ;;
      exited)
        result='{"projection":{"stage":{"activity":"done","worker":"exited"},"outcome":"succeeded","liveness":{"verdict":"exited"}}}'
        ;;
      *)
        result='{"projection":{"liveness":{"verdict":"unknown"}}}'
        ;;
    esac
    ;;
  orchestration:worker-stop)
    verb=stop; seconds=1
    if [ -f stop-unknown ]; then
      result='{"processAction":"stop_unknown"}'
    else
      result='{}'
    fi
    ;;
  orchestration:worker-start)
    title=""
    for arg do
      case "$arg" in
        --task-title=*) title="${arg#--task-title=}" ;;
      esac
    done
    echo "$title" >> start-requests
    verb=start; seconds=59
    if [ -f pause-worker-start ] && [ -p pause-in ] && [ -p pause-out ]; then
      printf 'requested\n' > pause-out
      read -r cmd < pause-in || cmd=abort
      case "$cmd" in
        resolve)
          read -r seq < dispatch-seq || seq=0
          seq=$((seq + 1))
          echo "$seq" > dispatch-seq
          did="ctx_clock_$seq"
          marker=$(printf '%s' "$title" | awk '{print $1}')
          printf '%s\t%s\n' "$did" "$marker" >> issued-dispatches
          printf '%s\n' "$did" > latest-dispatch
          echo "$title" >> starts
          touch marked
          result="{\"dispatchId\":\"$did\"}"
          ;;
        lose-started)
          read -r seq < dispatch-seq || seq=0
          seq=$((seq + 1))
          echo "$seq" > dispatch-seq
          did="ctx_clock_$seq"
          marker=$(printf '%s' "$title" | awk '{print $1}')
          printf '%s\t%s\n' "$did" "$marker" >> issued-dispatches
          printf '%s\n' "$did" > latest-dispatch
          echo "$title" >> starts
          touch marked
          result='{}'
          ;;
        *)
          touch marked
          result='{}'
          ;;
      esac
    else
      if [ -f fail-start ]; then
        read -r now < clock || exit 1
        echo "$((now + seconds))" > clock
        echo "$verb" >> calls
        exit 1
      fi
      read -r seq < dispatch-seq || seq=0
      seq=$((seq + 1))
      echo "$seq" > dispatch-seq
      did="ctx_clock_$seq"
      marker=$(printf '%s' "$title" | awk '{print $1}')
      printf '%s\t%s\n' "$did" "$marker" >> issued-dispatches
      printf '%s\n' "$did" > latest-dispatch
      if [ ! -f defer-outcome ]; then
        echo "$title" >> starts
      fi
      result="{\"dispatchId\":\"$did\"}"
      if [ -f lose ]; then
        touch marked
        result='{}'
      fi
    fi
    ;;
  orchestration:worker-list)
    verb=workers; seconds=1
    did="ctx_clock_1"
    if [ -s latest-dispatch ]; then
      did=$(tr -d '\n' < latest-dispatch)
    fi
    result="{\"workers\":[{\"taskId\":\"old\",\"dispatchId\":\"$did\"}],\"page\":{\"hasMore\":false}}"
    ;;
  record-start:*)
    if [ "$2" != "--repo" ] || [ "$3" != "alpha" ]; then
      echo "record-wrong-repo:$2:$3" >> calls
      exit 1
    fi
    if [ -f gate-down ]; then
      echo record-failed >> calls
      exit 1
    fi
    verb=record; seconds=29; result='{}'
    ;;
  *) exit 1 ;;
esac
read -r now < clock || exit 1
echo "$((now + seconds))" > clock
echo "$verb" >> calls
printf '{"ok":true,"result":%s}\n' "$result"
"#;
  let path = root.join("fake-orca");
  fs::write(&path, script.replace("@QUOTED_ROOT@", &quoted_root)).map_err(|e| format!("write fake-orca: {e}"))?;
  fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).map_err(|e| format!("chmod fake-orca: {e}"))?;
  AbsoluteProgram::new(&path).map_err(|e| format!("program: {e:?}"))
}
