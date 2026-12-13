//! `acknowledge-orca-run`：`orca_run_changed`（REV46-006）で止まった後のオフラインの回復（REV47-001）。
//!
//! 本番の排他ロック（`worksteal.lock`）を取れたとき（デーモンが止まっているとき）だけ、`orca run-current` の
//! 今の Run を DB に受け入れる。前の Run の未完了の起動命令は旧担当の不在・終了を照合し、
//! 現存する作業ツリーと未完了のゲート記録を引き継ぐ。ロックを取れない・今の Run を引けない・DB が無いときは、DB に触れずに 3 で終える。
//! 出力は件数と対象の起動命令の識別子だけで、パス・外部コマンドの出力・秘密は書かない。

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use worksteal_runtime::{
  AbsoluteProgram, AcknowledgedLaunch, ChildWorktreeLayout, ClockPort, DispatchRecord, IdempotencyKey, InstanceLock,
  InterruptOrder, LaunchOrder, LaunchReconciliation, OrcaCaller, OrcaCliAdapter, OrcaRunBinding, PortErrorKind,
  SecretsNotRead, SocketPath, SqliteStore, StartupOutcome, StopReconciliation, StoreError, SystemClock,
  ValidatedConfig, WorktreeAssignment, WorktreePath,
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
      CliExit::Success.after_write(out.write_all(render(binding, &launches, json).as_bytes()))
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
  if !Path::new(&config.daemon().work_dir).is_absolute() {
    return Err(failure(CliExit::ConfigError, "daemon.work_dir must be absolute"));
  }
  let socket = SocketPath::for_work_dir(&config.daemon().work_dir)
    .map_err(|_| failure(CliExit::ConfigError, "daemon.work_dir is too long for the control socket"))?;
  let _lock = InstanceLock::acquire(&socket).map_err(|error| {
    if error.kind() == std::io::ErrorKind::WouldBlock {
      failure(CliExit::Environment, "the daemon is running; stop the service before acknowledging the orca run")
    } else {
      failure(CliExit::Environment, "work_dir cannot be locked")
    }
  })?;
  let caller = caller(&config, context)?;
  let current = caller
    .current_run_id()
    .map_err(|_| failure(CliExit::Environment, "orca run-current failed for orca.caller_handle"))?
    .ok_or_else(|| failure(CliExit::Environment, "orca.caller_handle has no current run"))?;
  let db = config.database_path();
  if !db.exists() {
    return Err(failure(CliExit::Environment, "the database does not exist"));
  }
  let mut store = SqliteStore::open(&db, config.storage().busy_timeout_ms)
    .map_err(|_| failure(CliExit::Environment, "the database cannot be opened"))?;
  store
    .acknowledge_orca_run(
      (&current, &config.config_hash().to_hex()),
      SystemClock.now_secs(),
      |previous, order, prior| reconcile(&caller, previous, (&config, context), order, prior),
      &mut |run, keys, order| reconcile_stop(&caller, run, keys, order),
    )
    .map_err(|err| match err {
      | StoreError::RecoveryHeld(reason) => failure(CliExit::Environment, &reason),
      | _ => failure(CliExit::Environment, "the database cannot be updated"),
    })
}

/// 呼び出し元ハンドルで `orca run-current` を呼び、今の Run を返す。
fn caller(config: &ValidatedConfig, context: &CliContext<'_>) -> Result<OrcaCaller, Failure> {
  let handle = config
    .orca()
    .caller_handle
    .as_deref()
    .ok_or_else(|| failure(CliExit::ConfigError, "orca.caller_handle is not set"))?;
  let orca = AbsoluteProgram::resolve("orca", context.search_path.as_os_str())
    .map_err(|_| failure(CliExit::Environment, "orca is not on PATH"))?;
  OrcaCaller::new(orca, handle, child_env(context))
    .map_err(|_| failure(CliExit::ConfigError, "orca.caller_handle is invalid"))
}

fn reconcile(
  caller: &OrcaCaller,
  previous: Option<&str>,
  (config, context): (&ValidatedConfig, &CliContext<'_>),
  order: &LaunchOrder,
  prior: &DispatchRecord,
) -> Result<LaunchReconciliation, StoreError> {
  let launch = &order.launch;
  let marker = OrcaCliAdapter::idempotency_marker(&launch.idempotency_key);
  let held = |why: &str| {
    StoreError::RecoveryHeld(format!(
      "recovery held: {why}; repo={} task_id={} epoch={} marker={marker}",
      launch.repo,
      launch.task,
      launch.epoch.get()
    ))
  };
  let old = caller
    .clone()
    .with_run(previous.ok_or_else(|| held("previous run is unknown"))?)
    .map_err(|_| held("invalid previous run"))?;
  let dispatch =
    OrcaCliAdapter::reconcile_worker(&old, &launch.idempotency_key, prior.dispatch.as_ref()).map_err(|error| {
      match error.kind() {
        | PortErrorKind::LookupHeld(worksteal_runtime::LookupCause::Unconfirmed) => held(&format!(
          "the previous run's listing cannot confirm this launch never started; verify in Orca, then run `worksteal \
         confirm-not-started --config <path> --key {}` if confirmed never started",
          launch.idempotency_key
        )),
        | _ => held("verify the previous run's task, dispatch and process exit before retrying"),
      }
    })?;
  let path = reconcile_worktree(config, context, launch, prior.worktree.as_ref()).map_err(held)?;
  match (dispatch, path) {
    | (None, path) => Ok(LaunchReconciliation::NotStarted(path)),
    | (Some(dispatch), Some(worktree)) => Ok(LaunchReconciliation::Exited { dispatch, worktree }),
    | (Some(_), None) => Err(held("restore the previous worktree before retrying")),
  }
}

fn reconcile_stop(
  caller: &OrcaCaller,
  run: &str,
  (spawn_key, interrupt_key): (&IdempotencyKey, &IdempotencyKey),
  order: &InterruptOrder,
) -> Result<StopReconciliation, StoreError> {
  let marker = OrcaCliAdapter::idempotency_marker(spawn_key);
  let held = |why: &str| {
    StoreError::RecoveryHeld(format!(
      "recovery held: {why}; stop repo={} task_id={} epoch={} marker={marker}; identify the previous worker in run \
       {run}, stop it or confirm with `worksteal confirm-not-started --config <path> --key {interrupt_key}`, then \
       run acknowledge-orca-run again",
      order.repo,
      order.task,
      order.stale_epoch.get()
    ))
  };
  let old = caller.clone().with_run(run).map_err(|_| held("invalid previous run"))?;
  OrcaCliAdapter::reconcile_stop(&old, spawn_key).map_err(|error| {
    let cause = match error.kind() {
      | PortErrorKind::LookupHeld(cause) => cause.name(),
      | _ => "unavailable",
    };
    held(&format!("the worker to stop cannot be identified in the previous run ({cause})"))
  })
}

fn reconcile_worktree(
  config: &ValidatedConfig,
  context: &CliContext<'_>,
  launch: &worksteal_runtime::WorkerLaunch,
  prior: Option<&WorktreePath>,
) -> Result<Option<WorktreePath>, &'static str> {
  let settings = config
    .repositories()
    .iter()
    .find(|r| r.repo == launch.repo.as_str() && r.orca_repo_id == launch.orca_repo_id)
    .ok_or("restore the original repository configuration")?;
  let root = Path::new(&config.daemon().work_dir).join("worktrees").join(&settings.orca_repo_id);
  let clone = WorktreePath::parse(Path::new(&settings.local_clone_path)).map_err(|_| "invalid clone path")?;
  let layout = ChildWorktreeLayout::new(
    clone,
    WorktreePath::parse(&root).map_err(|_| "invalid child root")?,
    &settings.worktree.child_worktree_prefix,
  )
  .map_err(|_| "invalid worktree layout")?;
  let git = AbsoluteProgram::resolve("git", &context.search_path).map_err(|_| "git is unavailable")?;
  let env = child_env(context);
  let found = match &launch.worktree {
    | WorktreeAssignment::Existing(path) => {
      layout.verify_recovery_tree(path, &git, &env).map_err(|_| "restore the registered worktree before retrying")?;
      Some(path.clone())
    },
    | WorktreeAssignment::NewChild(plan) => layout
      .reconcile_child(plan, &git, &env)
      .map_err(|_| "verify the registered worktree, checked-out branch and directory before retrying")?,
  };
  if prior.is_some() && prior != found.as_ref() {
    return Err("restore the previous worktree at its registered location before retrying");
  }
  Ok(found)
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
  let retired = launches.iter().filter(|row| !row.record_start_pending).count();
  let text = |value: Option<&str>| value.unwrap_or("-").to_string();
  let epoch = |launch: &AcknowledgedLaunch| launch.epoch.map_or_else(|| "-".to_string(), |e| e.to_string());
  if json {
    let _ = write!(out, "{{\"orca_run\":{},\"dead_lettered\":{},\"launches\":[", quote(outcome(binding)), retired);
    for (i, launch) in launches.iter().enumerate() {
      let optional = |value: Option<&str>| value.map_or_else(|| "null".to_string(), quote);
      let _ = write!(
        out,
        "{}{{\"repo\":{},\"task_id\":{},\"epoch\":{},\"effect_type\":{},\"previous_status\":{},\"attempts\":{}{}}}",
        if i > 0 { "," } else { "" },
        optional(launch.repo.as_deref()),
        optional(launch.task.as_deref()),
        launch.epoch.map_or_else(|| "null".to_string(), |e| e.to_string()),
        quote(&launch.effect_type),
        quote(&launch.previous_status),
        launch.attempts,
        if launch.record_start_pending { ",\"record_start_pending\":true" } else { "" },
      );
    }
    out.push_str("]}\n");
  } else {
    let _ = writeln!(out, "orca_run={} dead_lettered={}", outcome(binding), retired);
    for launch in launches {
      let _ = writeln!(
        out,
        "{} repo={} task_id={} epoch={} effect_type={} previous_status={} attempts={}",
        if launch.record_start_pending { "record_start_pending" } else { "dead_letter" },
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
  use std::path::Path;

  use worksteal_domain::FencingEpoch;
  use worksteal_runtime::{
    AbsoluteProgram, AcknowledgedLaunch, IdempotencyKey, InterruptOrder, OrcaCaller, OrcaRunBinding, RepoId, TaskUlid,
    WorkerId,
  };

  use super::{reconcile_stop, render};

  fn launch() -> AcknowledgedLaunch {
    AcknowledgedLaunch {
      repo: Some("o/r".into()),
      task: Some("01ARZ3NDEKTSV4RRFFQ69G5FAV".into()),
      epoch: Some(3),
      effect_type: "SpawnWorker".into(),
      previous_status: "failed_retry".into(),
      attempts: 1,
      record_start_pending: false,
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

  #[test]
  fn reconcile_stop_held_message_embeds_actual_interrupt_key() {
    let caller =
      OrcaCaller::new(AbsoluteProgram::new(Path::new("/nonexistent/orca")).expect("prog"), "bot", Vec::new())
        .expect("caller");
    let spawn = IdempotencyKey::parse("spawn:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:3").expect("spawn");
    let interrupt = IdempotencyKey::parse("interrupt:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:3").expect("interrupt");
    let order = InterruptOrder {
      channel: None,
      target_bot: None,
      repo: RepoId::parse("o/r").expect("repo"),
      worker: WorkerId::parse("w-1").expect("worker"),
      task: TaskUlid::parse("01ARZ3NDEKTSV4RRFFQ69G5FAV").expect("task"),
      stale_epoch: FencingEpoch::new(3).expect("epoch"),
      dispatch: None,
      lookup_run: Some("run_old".into()),
    };
    let err = reconcile_stop(&caller, "run_old", (&spawn, &interrupt), &order).expect_err("must hold");
    let text = err.to_string();
    assert!(text.contains("--key interrupt:o/r:01ARZ3NDEKTSV4RRFFQ69G5FAV:3"), "{text}");
    assert!(!text.contains("<idempotency-key>"), "{text}");
  }
}
