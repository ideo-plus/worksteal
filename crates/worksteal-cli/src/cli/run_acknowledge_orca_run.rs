//! `acknowledge-orca-run`：`orca_run_changed`（REV46-006）で止まった後のオフラインの回復（REV47-001）。
//!
//! 本番の排他ロック（`worksteal.lock`）を取れたとき（デーモンが止まっているとき）だけ、`orca run-current` の
//! 今の Run を DB に受け入れる。前の Run で配送を始めた起動命令（`in_flight`・`failed_retry`）は `dead_letter` に
//! 移して監査行を書く。ロックを取れない・今の Run を引けない・DB が無いときは、DB に触れずに 3 で終える。
//! 出力は件数と対象の起動命令の識別子だけで、パス・外部コマンドの出力・秘密は書かない。

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use worksteal_runtime::{
  AbsoluteProgram, AcknowledgedLaunch, ClockPort, InstanceLock, OrcaCaller, OrcaRunBinding, SecretsNotRead, SocketPath,
  SqliteStore, StartupOutcome, SystemClock, ValidatedConfig,
};

use super::json_text::quote;
use super::run_doctor::child_env;
use super::{CliContext, CliExit};

/// 受け入れて結果を `out` へ書く。設定の違反は 2、デーモンが稼働中・Run を引けない・DB の異常は 3。
pub(crate) fn run_acknowledge_orca_run(
  path: &Path,
  json: bool,
  context: &CliContext<'_>,
  (out, err): (&mut dyn Write, &mut dyn Write),
) -> CliExit {
  match acknowledge(path, context) {
    | Ok((binding, launches)) => {
      let _ = out.write_all(render(binding, &launches, json).as_bytes());
      CliExit::Success
    },
    | Err((exit, message)) => {
      let _ = err.write_all(message.as_bytes());
      exit
    },
  }
}

type Failure = (CliExit, String);

fn acknowledge(path: &Path, context: &CliContext<'_>) -> Result<(OrcaRunBinding, Vec<AcknowledgedLaunch>), Failure> {
  let config = StartupOutcome::validate_config(path, &SecretsNotRead)
    .map_err(|outcome| (CliExit::from_code(outcome.exit_code()), outcome.stderr().to_string()))?;
  let socket = SocketPath::for_work_dir(&config.daemon().work_dir)
    .map_err(|_| failure(CliExit::ConfigError, "daemon.work_dir is too long for the control socket"))?;
  let _lock = InstanceLock::acquire(&socket).map_err(|error| {
    if error.kind() == std::io::ErrorKind::WouldBlock {
      failure(CliExit::Environment, "the daemon is running; stop the service before acknowledging the orca run")
    } else {
      failure(CliExit::Environment, "work_dir cannot be locked")
    }
  })?;
  let current = current_run(&config, context)?;
  let db = Path::new(&config.storage().sqlite_path);
  if !db.exists() {
    return Err(failure(CliExit::Environment, "the database does not exist"));
  }
  let mut store = SqliteStore::open(db, config.storage().busy_timeout_ms)
    .map_err(|_| failure(CliExit::Environment, "the database cannot be opened"))?;
  store
    .acknowledge_orca_run(&current, SystemClock.now_secs())
    .map_err(|_| failure(CliExit::Environment, "the database cannot be updated"))
}

/// 呼び出し元ハンドルで `orca run-current` を呼び、今の Run を返す。
fn current_run(config: &ValidatedConfig, context: &CliContext<'_>) -> Result<String, Failure> {
  let handle = config
    .orca()
    .caller_handle
    .as_deref()
    .ok_or_else(|| failure(CliExit::ConfigError, "orca.caller_handle is not set"))?;
  let orca = AbsoluteProgram::resolve("orca", context.search_path.as_os_str())
    .map_err(|_| failure(CliExit::Environment, "orca is not on PATH"))?;
  let caller = OrcaCaller::new(orca, handle, child_env(context))
    .map_err(|_| failure(CliExit::ConfigError, "orca.caller_handle is invalid"))?;
  match caller.current_run_id() {
    | Ok(Some(run)) => Ok(run),
    | Ok(None) => Err(failure(CliExit::Environment, "orca.caller_handle has no current run")),
    | Err(_) => Err(failure(CliExit::Environment, "orca run-current failed for orca.caller_handle")),
  }
}

fn failure(exit: CliExit, why: &str) -> Failure {
  (exit, format!("worksteal: {why}\n"))
}

const fn outcome(binding: OrcaRunBinding) -> &'static str {
  match binding {
    | OrcaRunBinding::Unchanged => "unchanged",
    | OrcaRunBinding::Recorded => "recorded",
    | OrcaRunBinding::Refused => "acknowledged",
  }
}

fn render(binding: OrcaRunBinding, launches: &[AcknowledgedLaunch], json: bool) -> String {
  let mut out = String::new();
  let text = |value: Option<&str>| value.unwrap_or("-").to_string();
  let epoch = |launch: &AcknowledgedLaunch| launch.epoch.map_or_else(|| "-".to_string(), |e| e.to_string());
  if json {
    let _ =
      write!(out, "{{\"orca_run\":{},\"dead_lettered\":{},\"launches\":[", quote(outcome(binding)), launches.len());
    for (i, launch) in launches.iter().enumerate() {
      let optional = |value: Option<&str>| value.map_or_else(|| "null".to_string(), quote);
      let _ = write!(
        out,
        "{}{{\"repo\":{},\"task_id\":{},\"epoch\":{},\"effect_type\":{},\"previous_status\":{},\"attempts\":{}}}",
        if i > 0 { "," } else { "" },
        optional(launch.repo.as_deref()),
        optional(launch.task.as_deref()),
        launch.epoch.map_or_else(|| "null".to_string(), |e| e.to_string()),
        quote(&launch.effect_type),
        quote(&launch.previous_status),
        launch.attempts
      );
    }
    out.push_str("]}\n");
  } else {
    let _ = writeln!(out, "orca_run={} dead_lettered={}", outcome(binding), launches.len());
    for launch in launches {
      let _ = writeln!(
        out,
        "dead_letter repo={} task_id={} epoch={} effect_type={} previous_status={} attempts={}",
        text(launch.repo.as_deref()),
        text(launch.task.as_deref()),
        epoch(launch),
        launch.effect_type,
        launch.previous_status,
        launch.attempts
      );
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use worksteal_runtime::{AcknowledgedLaunch, OrcaRunBinding};

  use super::render;

  fn launch() -> AcknowledgedLaunch {
    AcknowledgedLaunch {
      repo: Some("o/r".into()),
      task: Some("01ARZ3NDEKTSV4RRFFQ69G5FAV".into()),
      epoch: Some(3),
      effect_type: "SpawnWorker".into(),
      previous_status: "failed_retry".into(),
      attempts: 1,
    }
  }

  #[test]
  fn the_result_lists_each_dead_lettered_launch_in_text_and_json() {
    let text = render(OrcaRunBinding::Refused, &[launch()], false);
    assert_eq!(
      text,
      "orca_run=acknowledged dead_lettered=1\ndead_letter repo=o/r task_id=01ARZ3NDEKTSV4RRFFQ69G5FAV epoch=3 \
       effect_type=SpawnWorker previous_status=failed_retry attempts=1\n"
    );
    let json = render(OrcaRunBinding::Refused, &[launch()], true);
    assert_eq!(
      json,
      "{\"orca_run\":\"acknowledged\",\"dead_lettered\":1,\"launches\":[{\"repo\":\"o/r\",\
       \"task_id\":\"01ARZ3NDEKTSV4RRFFQ69G5FAV\",\"epoch\":3,\"effect_type\":\"SpawnWorker\",\
       \"previous_status\":\"failed_retry\",\"attempts\":1}]}\n"
    );
    assert_eq!(render(OrcaRunBinding::Unchanged, &[], false), "orca_run=unchanged dead_lettered=0\n");
    assert_eq!(
      render(OrcaRunBinding::Recorded, &[], true),
      "{\"orca_run\":\"recorded\",\"dead_lettered\":0,\"launches\":[]}\n"
    );
  }
}
