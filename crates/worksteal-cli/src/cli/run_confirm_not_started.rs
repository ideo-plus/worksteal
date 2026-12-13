//! `confirm-not-started`：外部確認を終えた運用者が対象キー 1 件を明示的に未起動確認済みへ進める（Issue #73 案 1a）。
//!
//! - `--key <idempotency-key>` の 1 件明示指定のみを受け付け、全件一括ワイルドカードは提供しない。
//! - `--dry-run` は DB を読み取り専用（`ReadOnlySnapshot`）で評価し、DB・ファイル・外部コマンドへの副作用を 0 とする。
//! - 本番実行は排他ロック（`worksteal.lock`）取得後に 1 トランザクションで更新・監査ログ記録を行い、再実行は冪等に収束する。

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use worksteal_runtime::{
  ClockPort, ConfirmNotStartedOutcome, IdempotencyKey, InstanceLock, ReadOnlySnapshot, SecretsNotRead, SocketPath,
  SqliteStore, StartupOutcome, StoreError, SystemClock,
};

use super::CliExit;
use super::json_text::quote;

type Failure = (CliExit, String);

/// 1 件の未起動確認を実行し、結果と構造化ログを出力する。
pub(crate) fn run_confirm_not_started(
  path: &Path,
  key: &IdempotencyKey,
  (dry_run, json): (bool, bool),
  (out, err): (&mut dyn Write, &mut dyn Write),
) -> CliExit {
  match execute(path, key, dry_run) {
    | Ok(outcome) => {
      let log_line = render_structured_log(&outcome);
      let _ = writeln!(err, "{log_line}");
      CliExit::Success.after_write(out.write_all(render_output(&outcome, json).as_bytes()))
    },
    | Err((exit, message)) => {
      let _ = err.write_all(message.as_bytes());
      exit
    },
  }
}

fn execute(path: &Path, key: &IdempotencyKey, dry_run: bool) -> Result<ConfirmNotStartedOutcome, Failure> {
  let config = StartupOutcome::validate_config(path, &SecretsNotRead)
    .map_err(|outcome| (CliExit::from_code(outcome.exit_code()), outcome.stderr().to_string()))?;
  let db = config.database_path();
  if !db.exists() {
    return Err(failure(CliExit::Environment, "the database does not exist"));
  }
  if dry_run {
    return ReadOnlySnapshot::preview_confirm_not_started(&db, key).map_err(map_store_error);
  }
  if !Path::new(&config.daemon().work_dir).is_absolute() {
    return Err(failure(CliExit::ConfigError, "daemon.work_dir must be absolute"));
  }
  let socket = SocketPath::for_work_dir(&config.daemon().work_dir)
    .map_err(|_| failure(CliExit::ConfigError, "daemon.work_dir is too long for the control socket"))?;
  let _lock = InstanceLock::acquire(&socket).map_err(|error| {
    if error.kind() == std::io::ErrorKind::WouldBlock {
      failure(CliExit::Environment, "the daemon is running; stop the service before confirming not-started")
    } else {
      failure(CliExit::Environment, "work_dir cannot be locked")
    }
  })?;
  let mut store = SqliteStore::open(&db, config.storage().busy_timeout_ms)
    .map_err(|_| failure(CliExit::Environment, "the database cannot be opened"))?;
  store.confirm_not_started(key, SystemClock.now_secs()).map_err(map_store_error)
}

fn map_store_error(error: StoreError) -> Failure {
  match error {
    | StoreError::RecoveryHeld(reason) => failure(CliExit::Rejected, &reason),
    | _ => failure(CliExit::Environment, "the database cannot be updated"),
  }
}

fn failure(exit: CliExit, message: &str) -> Failure {
  (exit, format!("worksteal: {message}\n"))
}

fn status_label(outcome: &ConfirmNotStartedOutcome) -> &'static str {
  if outcome.already_confirmed {
    "already_confirmed"
  } else if outcome.dry_run {
    "would_confirm"
  } else {
    "confirmed"
  }
}

fn render_structured_log(outcome: &ConfirmNotStartedOutcome) -> String {
  let task = outcome.task.as_ref().map_or_else(|| "null".to_string(), |t| quote(t.as_str()));
  format!(
    "{{\"event\":\"operator_confirmed_not_started\",\"status\":{},\"dry_run\":{},\"key\":{},\"repo\":{},\"task\":{},\
     \"kind\":{}}}",
    quote(status_label(outcome)),
    outcome.dry_run,
    quote(outcome.key.as_str()),
    quote(outcome.repo.as_str()),
    task,
    quote(outcome.kind.as_str()),
  )
}

fn render_output(outcome: &ConfirmNotStartedOutcome, json: bool) -> String {
  if json {
    return format!("{}\n", render_structured_log(outcome));
  }
  let mut out = String::new();
  let _ = writeln!(
    out,
    "{}: key={} repo={} kind={} dry_run={}",
    status_label(outcome),
    outcome.key,
    outcome.repo,
    outcome.kind.as_str(),
    outcome.dry_run
  );
  out
}
