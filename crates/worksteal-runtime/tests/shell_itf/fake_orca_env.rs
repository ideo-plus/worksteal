//! Shell ITF リプレイ用の決定論的な偽 Orca（同期点・模擬時計）と実 SQLite 環境。
//! 実時間の `sleep` は一切使用しない。

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use tempfile::TempDir;
use worksteal_domain::{GlobalHostBudget, Permille, TimestampSecs};
use worksteal_runtime::{
  AbsoluteProgram, ChildWorktreeLayout, EnvSnapshot, FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget,
  FakeNotifier, HostBudgetSample, IdempotencyKey, OrcaCaller, OrcaCliAdapter, PortBundle, ReadOnlySnapshot,
  RepoDisplayNames, RepoId, RuntimeCore, RuntimeInput, SqliteStore, StartGateClient, StartupOutcome, SyncDriver,
  TaskUlid, WorktreePath,
};

use crate::expected_state::ShellKnowledge;

pub const ALPHA: &str = "acme/alpha";
const SECRET_ENV: &str = "WORKSTEAL_WEBHOOK_SECRET";
const GATE_COMMAND: &str = "/usr/local/bin/claude-start-gate";
const EMPTY_LISTING: &str = r#"{"runId":"run_clock","count":0,"tasks":[]}"#;

/// 偽 Orca の履歴と実 SQLite の独立観測を行う Shell 環境。
pub struct FakeOrcaSyncEnv {
  pub dir: TempDir,
  pub core: Option<RuntimeCore<SqliteStore>>,
  pub github: FakeGitHub,
  pub git: FakeGitWorktree,
  pub host: FakeHostBudget,
  pub notifier: FakeNotifier,
  pub now: u64,
}

impl FakeOrcaSyncEnv {
  /// 一時 SQLite・設定 YAML・偽 Orca スクリプトを構築し、`StartupOutcome::boot` で起動する。
  pub fn new() -> Result<Self, String> {
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir: {e}"))?;
    let db = dir.path().join("state").join("worksteal.db");
    let yaml = format!(
      "schema_version: 1\ndaemon:\n  work_dir: /var/lib/worksteal\nstorage:\n  sqlite_path: {}\nwebhook:\n  \
       secret_env: {SECRET_ENV}\norca:\n  start_gate_command: {GATE_COMMAND}\nrepositories:\n  - repo: {ALPHA}\n    \
       orca_repo_id: 00000000-0000-4000-8000-000000000000\n    local_clone_path: /srv/repos/r0\n    lieutenant_bot: \
       lieutenant\n    max_workers: 1\n    allowed_agents: [claude]\n    allowed_models: [gemini-4-neon-medium]\n    \
       forbidden_models: [\"*high*\", \"*xhigh*\"]\n",
      db.display()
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
    };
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

  /// 偽 Orca バイナリへ `task-list` および `worker-show` を実際に実行し、旧 Run の照合結果を観測する。
  pub fn query_old_run_verdict(&self, marker: &str) -> Result<ShellKnowledge, String> {
    let fake = write_fake_orca_script(self.dir.path())?;
    let list_out = Command::new(fake.as_path())
      .args(["orchestration", "task-list", "--run=run_clock"])
      .output()
      .map_err(|e| format!("run fake-orca task-list: {e}"))?;
    if !list_out.status.success() {
      return Ok(ShellKnowledge::Unknown);
    }
    let list_json: Value = serde_json::from_slice(&list_out.stdout).map_err(|e| format!("parse task-list: {e}"))?;
    let tasks = list_json["result"]["tasks"].as_array().ok_or_else(|| "task-list missing tasks array".to_string())?;
    let found = tasks.iter().any(|t| t["title"].as_str().is_some_and(|title| title.contains(marker)));
    if !found {
      return Ok(ShellKnowledge::NotStarted);
    }
    let show_out = Command::new(fake.as_path())
      .args(["orchestration", "worker-show", "--dispatch=ctx_old"])
      .output()
      .map_err(|e| format!("run fake-orca worker-show: {e}"))?;
    if !show_out.status.success() {
      return Ok(ShellKnowledge::Unknown);
    }
    let show_json: Value = serde_json::from_slice(&show_out.stdout).map_err(|e| format!("parse worker-show: {e}"))?;
    match show_json["result"]["projection"]["liveness"]["verdict"].as_str() {
      | Some("live") => Ok(ShellKnowledge::Alive),
      | Some("exited") => Ok(ShellKnowledge::Exited),
      | _ => Ok(ShellKnowledge::Unknown),
    }
  }

  /// 偽 Orca の `task-list` 照合結果に冪等印を書き込む。
  pub fn write_listing_marker(&self, key: &IdempotencyKey) -> Result<(), String> {
    let marker = OrcaCliAdapter::idempotency_marker(key);
    let body = json!({
      "runId": "run_clock",
      "count": 1,
      "tasks": [{"id": "old", "title": marker}],
    })
    .to_string();
    fs::write(self.dir.path().join("listing"), body).map_err(|e| format!("write listing: {e}"))
  }

  /// 偽 Orca の外部結果判明ログ（`starts`）へ確定した起動の印を 1 行記録する。
  pub fn record_external_start_resolved(&self, marker: &str) -> Result<(), String> {
    let path = self.dir.path().join("starts");
    let mut text = fs::read_to_string(&path).map_err(|e| format!("read starts: {e}"))?;
    if !text.lines().any(|line| line.contains(marker)) {
      text.push_str(&format!("{marker}\n"));
      fs::write(path, text).map_err(|e| format!("write starts: {e}"))?;
    }
    Ok(())
  }

  /// 旧 Run 確認後の `acknowledge-orca-run` に相当する旧世代 Launch 行の `dead_letter` 化と
  /// 確認済み作業ツリーパスの記録を、同一 SQLite トランザクション内で原子的に確定する。
  pub fn acknowledge_old_launch_dead_letter(
    &self,
    idempotency_key: &str,
    worktree: &WorktreePath,
  ) -> Result<(), String> {
    let mut db = Connection::open(self.db_path()).map_err(|e| format!("open sqlite rw: {e}"))?;
    let tx = db.transaction().map_err(|e| format!("begin tx: {e}"))?;
    let updated = tx
      .execute(
        "UPDATE outbox_entries SET status = 'dead_letter', last_error_code = 'OrcaRunAcknowledged' WHERE idempotency_key = ?1",
        [idempotency_key],
      )
      .map_err(|e| format!("update dead_letter: {e}"))?;
    if updated != 1 {
      return Err(format!(
        "acknowledge_old_launch_dead_letter expected 1 row for {idempotency_key}, updated {updated}"
      ));
    }
    tx.execute(
      "UPDATE worker_dispatches SET worktree_path = COALESCE(worktree_path, ?1) WHERE repo_id = ?2",
      rusqlite::params![worktree.as_path().display().to_string(), ALPHA],
    )
    .map_err(|e| format!("update worktree: {e}"))?;
    tx.commit().map_err(|e| format!("commit tx: {e}"))
  }

  /// DB 確定前クラッシュ（未起動）の `InFlight` 永続化状態（`status='in_flight', last_error_code=NULL`）を再現する。
  pub fn simulate_in_flight_crash(&self, idempotency_key: &str) -> Result<(), String> {
    let db = Connection::open(self.db_path()).map_err(|e| format!("open sqlite rw: {e}"))?;
    let updated = db
      .execute(
        "UPDATE outbox_entries SET status = 'in_flight', last_error_code = NULL WHERE idempotency_key = ?1",
        [idempotency_key],
      )
      .map_err(|e| format!("update in_flight: {e}"))?;
    if updated != 1 {
      return Err(format!("simulate_in_flight_crash expected 1 row for {idempotency_key}, updated {updated}"));
    }
    Ok(())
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

  /// `SyncDriver` で入力を 1 ラウンド実行し、`report.interrupted` を返す。
  pub fn drive(&mut self, input: RuntimeInput, stop_at_sim_secs: Option<u64>) -> Result<bool, String> {
    let mut orca = build_clocked_orca(self.dir.path())?;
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

  /// 実 SQLite を読み取り専用で再オープンし、全 dispatch 行＋outbox 行を独立に読み取る。
  pub fn read_sqlite_committed(&self, task: &TaskUlid) -> Result<Vec<SqliteDispatchRow>, String> {
    let _ = ReadOnlySnapshot::load(&self.db_path()).map_err(|e| format!("ReadOnlySnapshot::load: {e:?}"))?;
    let db = Connection::open_with_flags(self.db_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
      .map_err(|e| format!("open sqlite ro: {e}"))?;
    let mut stmt = db
      .prepare(
        "SELECT d.epoch, d.dispatch_id, o.idempotency_key, o.status, o.last_error_code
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
        Ok(SqliteDispatchRow {
          epoch,
          dispatch_id: row.get(1)?,
          idempotency_key: row.get(2)?,
          outbox_status: row.get(3)?,
          last_error_code: row.get(4)?,
        })
      })
      .map_err(|e| format!("query sqlite: {e}"))?
      .collect::<Result<Vec<_>, _>>()
      .map_err(|e| format!("collect sqlite: {e}"))?;
    Ok(rows)
  }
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

fn build_clocked_orca(root: &Path) -> Result<OrcaCliAdapter, String> {
  let fake = write_fake_orca_script(root)?;
  let caller = OrcaCaller::new(fake.clone(), "test", Vec::new())
    .map_err(|e| format!("caller: {e:?}"))?
    .with_run("run_clock")
    .map_err(|e| format!("run: {e:?}"))?;
  let names = RepoDisplayNames::parse(&json!({"repos": [{"id": "id", "displayName": "alpha"}]}))
    .map_err(|e| format!("repos: {e:?}"))?;
  let gate = StartGateClient::new(fake, Vec::new()).with_repo(FakeOrcaSyncEnv::repo_id()?, "id", &names);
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
    verb=list; seconds=59
    result='{"runId":"run_clock","count":0,"tasks":[]}'
    if [ -f marked ] && [ ! -f hidden ] && [ -s listing ]; then
      result=$(cat listing)
    fi
    ;;
  orchestration:worker-show)
    verb=show; seconds=1
    verdict=$(tr -d '\n' < old-verdict)
    result="{\"projection\":{\"liveness\":{\"verdict\":\"$verdict\"}}}"
    ;;
  orchestration:worker-stop)
    verb=stop; seconds=1; result='{}'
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
