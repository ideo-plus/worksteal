//! `doctor`：起動の前提を読み取りだけで点検する（設計書 §4.1、Issue #32 の U-1・U-3・U-5、REV46-006）。
//!
//! 外部コマンドの出力・パス・環境変数の値は書かない。各項目は固定の説明と数値だけを持つ。

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use worksteal_runtime::{
  AbsoluteProgram, BoundedProcessRunner, ConfigViolation, EnvValue, EnvVarName, EscalationChannel, HostBudgetMonitor,
  OrcaCaller, OrcaRunBinding, ProcessOutcome, ProcessSpec, ReadOnlySnapshot, RepoDisplayNames, SocketPath,
  StartupSequence, StoreError, StoredMeta, ValidatedConfig,
};

use super::json_text::quote;
use super::render_launchd_plist::LABEL;
use super::run_validate_config::validate;
use super::{CheckLevel, CliContext, CliExit, DoctorCheck};

/// `lsof` 1 回の所要時間がこれを超えたら警告（U-5）。
const LSOF_SLOW: Duration = Duration::from_secs(5);
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// 点検して `out` へ書く。1 つでも実行環境の `fail` があれば 3、設定の違反だけなら 2、それ以外は 0。
pub(crate) fn run_doctor(config: &Path, json: bool, context: &CliContext<'_>, out: &mut dyn Write) -> CliExit {
  let checks = inspect(config, context);
  verdict(&checks).after_write(out.write_all(render(&checks, json).as_bytes()))
}

fn verdict(checks: &[DoctorCheck]) -> CliExit {
  let failed =
    |violation: bool| checks.iter().any(|check| check.level == CheckLevel::Fail && check.config_violation == violation);
  if failed(false) {
    CliExit::Environment
  } else if failed(true) {
    CliExit::ConfigError
  } else {
    CliExit::Success
  }
}

fn inspect(path: &Path, context: &CliContext<'_>) -> Vec<DoctorCheck> {
  let config = match validate(path, context, false) {
    | Ok(config) => config,
    | Err(violations) => return violations.iter().map(|v| violation("config", v)).collect(),
  };
  let mut checks = vec![DoctorCheck::new("config", CheckLevel::Ok, "valid")];
  checks.extend(StartupSequence::production_violations(&config).iter().map(|v| violation("production", v)));
  let env = child_env(context);
  let (orca, lsof) = commands(&config, context, &mut checks);
  let current_run = orca.and_then(|orca| orca_checks(&config, orca, &env, &mut checks));
  if let Some(lsof) = lsof {
    checks.push(lsof_check(lsof, &env));
  }
  local_checks(&config, current_run.as_deref(), &mut checks);
  if cfg!(target_os = "macos") {
    checks.push(launchd_check(context, &env));
  }
  checks
}

fn violation(scope: &str, violation: &ConfigViolation) -> DoctorCheck {
  DoctorCheck::violation(format!("{scope}:{}", violation.path()), violation.code().as_str())
}

/// 子プロセスへ渡す環境（`PATH` と `HOME` だけ。本番のポートと同じ許可リスト）。
pub(crate) fn child_env(context: &CliContext<'_>) -> Vec<(EnvVarName, String)> {
  let path = context.search_path.to_str().map(str::to_string);
  [("PATH", path), ("HOME", context.home.clone())]
    .into_iter()
    .filter_map(|(name, value)| Some((EnvVarName::parse(name)?, value?)))
    .collect()
}

/// 外部コマンドの絶対パスの解決。`orca` と `lsof` を返す。
fn commands(
  config: &ValidatedConfig,
  context: &CliContext<'_>,
  checks: &mut Vec<DoctorCheck>,
) -> (Option<AbsoluteProgram>, Option<AbsoluteProgram>) {
  let search = context.search_path.as_os_str();
  // 固定の場所は実際にファイルがあるときだけ使い、なければ `search` を引く（デーモンの `fixed_programs` と同じ）。
  let mut resolve = |label: &str, name: &str, fixed: Option<&str>, search: &OsStr, required: bool| {
    let found = match fixed {
      | Some(fixed) => AbsoluteProgram::fixed_or_resolve(Path::new(fixed), name, search).ok(),
      | None => AbsoluteProgram::resolve(name, search).ok(),
    };
    let level = match (&found, required) {
      | (Some(_), _) => CheckLevel::Ok,
      | (None, true) => CheckLevel::Fail,
      | (None, false) => CheckLevel::Warn,
    };
    let detail = if found.is_some() { "resolved to an absolute path" } else { "not found" };
    checks.push(DoctorCheck::new(format!("command:{label}"), level, detail));
    found
  };
  for name in ["gh", "git"] {
    resolve(name, name, None, search, true);
  }
  let orca = resolve("orca", "orca", None, search, true);
  let lsof = resolve("lsof", "lsof", Some(HostBudgetMonitor::LSOF_PATH), search, true);
  resolve("sysctl", "sysctl", Some(HostBudgetMonitor::SYSCTL_PATH), search, true);
  let heavy = &config.global_limits().heavy_queue;
  if heavy.enabled {
    // 絶対パスの `binary_path` はデーモンもその場所だけを使うので、検索パスへは戻らない。
    let fixed = Path::new(&heavy.binary_path).is_absolute().then_some(heavy.binary_path.as_str());
    let search = if fixed.is_some() { OsStr::new("") } else { search };
    resolve("heavy-queue", &heavy.binary_path, fixed, search, true);
  }
  if cfg!(target_os = "macos") {
    resolve("plutil", "plutil", Some("/usr/bin/plutil"), search, false);
  }
  (orca, lsof)
}

/// `run-current`・`worker-start` の旗（U-1・U-3）・`orca repo list`・`orca bot list`。今の Run を返す。
fn orca_checks(
  config: &ValidatedConfig,
  orca: AbsoluteProgram,
  env: &[(EnvVarName, String)],
  checks: &mut Vec<DoctorCheck>,
) -> Option<String> {
  let Some(handle) = config.orca().caller_handle.as_deref() else {
    checks.push(DoctorCheck::new("orca:run_current", CheckLevel::Fail, "orca.caller_handle is not set"));
    return None;
  };
  let Ok(caller) = OrcaCaller::new(orca, handle, env.to_vec()) else {
    checks.push(DoctorCheck::new("orca:run_current", CheckLevel::Fail, "orca.caller_handle is invalid"));
    return None;
  };
  let run = caller.current_run_id();
  checks.push(match &run {
    | Ok(Some(_)) => DoctorCheck::new("orca:run_current", CheckLevel::Ok, "the caller handle has a current run"),
    | Ok(None) => DoctorCheck::new("orca:run_current", CheckLevel::Fail, "the caller handle has no current run"),
    | Err(_) => DoctorCheck::new("orca:run_current", CheckLevel::Fail, "orca run-current failed"),
  });
  checks.push(match caller.worker_start_supports_from_and_path() {
    | Ok(true) => DoctorCheck::new("orca:worker_start", CheckLevel::Ok, "accepts --from and --worktree path:"),
    | Ok(false) => DoctorCheck::new("orca:worker_start", CheckLevel::Fail, "lacks --from or --worktree path:"),
    | Err(_) => DoctorCheck::new("orca:worker_start", CheckLevel::Fail, "orca worker-start --help failed"),
  });
  repo_checks(config, &caller, checks);
  bot_checks(config, &caller, checks);
  run.ok().flatten()
}

fn repo_checks(config: &ValidatedConfig, caller: &OrcaCaller, checks: &mut Vec<DoctorCheck>) {
  let Ok(names) = RepoDisplayNames::load(caller) else {
    checks.push(DoctorCheck::new("orca:repo_list", CheckLevel::Fail, "orca repo list failed"));
    return;
  };
  for repo in config.repositories() {
    let (level, detail) = match names.display_name(&repo.orca_repo_id) {
      | Some(_) => (CheckLevel::Ok, "orca_repo_id is registered"),
      | None => (CheckLevel::Fail, "orca_repo_id is not in orca repo list"),
    };
    checks.push(DoctorCheck::new(format!("orca_repo:{}", repo.repo), level, detail));
  }
}

fn bot_checks(config: &ValidatedConfig, caller: &OrcaCaller, checks: &mut Vec<DoctorCheck>) {
  let Ok(bots) = caller.bot_names() else {
    checks.push(DoctorCheck::new("orca:bot_list", CheckLevel::Fail, "orca bot list failed"));
    return;
  };
  for repo in config.repositories() {
    let mut wanted = vec![("lieutenant_bot", repo.lieutenant_bot.as_str())];
    if repo.escalation.channel == EscalationChannel::OrcaMail && repo.escalation.target_bot != repo.lieutenant_bot {
      wanted.push(("escalation_target_bot", repo.escalation.target_bot.as_str()));
    }
    for (field, bot) in wanted {
      let (level, detail) = if bots.iter().any(|name| name == bot) {
        (CheckLevel::Ok, "the bot exists")
      } else {
        (CheckLevel::Fail, "the bot is not in orca bot list")
      };
      checks.push(DoctorCheck::new(format!("{field}:{}", repo.repo), level, detail));
    }
  }
}

/// U-5：`lsof` を 1 回（自分の作業ディレクトリだけ）走らせ、終了コードと所要時間を確かめる。
fn lsof_check(lsof: AbsoluteProgram, env: &[(EnvVarName, String)]) -> DoctorCheck {
  let pid = std::process::id().to_string();
  let args = ["-a", "-p", pid.as_str(), "-d", "cwd", "-Fn"];
  let started = Instant::now();
  let outcome = probe(lsof, &args, env);
  let elapsed = started.elapsed();
  let millis = elapsed.as_millis();
  match outcome {
    | ProcessOutcome::Exited { code: 0, .. } if elapsed > LSOF_SLOW => {
      DoctorCheck::new("lsof", CheckLevel::Warn, format!("exit code 0 in {millis} ms (slow)"))
    },
    | ProcessOutcome::Exited { code: 0, .. } => {
      DoctorCheck::new("lsof", CheckLevel::Ok, format!("exit code 0 in {millis} ms"))
    },
    | ProcessOutcome::Exited { code, .. } => {
      DoctorCheck::new("lsof", CheckLevel::Fail, format!("exit code {code} in {millis} ms"))
    },
    | ProcessOutcome::TimedOut => {
      DoctorCheck::new("lsof", CheckLevel::Fail, format!("did not finish within {} s", PROBE_TIMEOUT.as_secs()))
    },
    | ProcessOutcome::Signaled => DoctorCheck::new("lsof", CheckLevel::Fail, "terminated by a signal"),
    | ProcessOutcome::SpawnFailed(kind) => {
      DoctorCheck::new("lsof", CheckLevel::Fail, format!("could not start ({kind})"))
    },
  }
}

fn probe(program: AbsoluteProgram, args: &[&str], env: &[(EnvVarName, String)]) -> ProcessOutcome {
  let mut spec = ProcessSpec::new(program);
  spec.args = args.iter().map(OsString::from).collect();
  spec.env = env.iter().map(|(name, value)| (name.clone(), EnvValue::Plain(value.clone()))).collect();
  spec.timeout = PROBE_TIMEOUT;
  spec.stdout_limit = 64 * 1024;
  spec.stderr_limit = 64 * 1024;
  BoundedProcessRunner::run(&spec)
}

/// ソケットのパス長・`work_dir` の権限・DB のスキーマ指紋・Run の照合（REV46-006）。
fn local_checks(config: &ValidatedConfig, current_run: Option<&str>, checks: &mut Vec<DoctorCheck>) {
  let work_dir = &config.daemon().work_dir;
  let socket = SocketPath::for_work_dir(work_dir).map(|socket| socket.as_path().as_os_str().len());
  checks.push(match socket {
    | Ok(len) => {
      DoctorCheck::new("socket_path", CheckLevel::Ok, format!("{len} bytes (limit {})", SocketPath::MAX_BYTES))
    },
    | Err(len) => {
      DoctorCheck::new("socket_path", CheckLevel::Fail, format!("{len} bytes (limit {})", SocketPath::MAX_BYTES))
    },
  });
  checks.push(match std::fs::symlink_metadata(work_dir) {
    | Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
      DoctorCheck::new("work_dir", CheckLevel::Warn, "not created yet")
    },
    | Ok(meta) if meta.is_dir() && meta.permissions().mode() & 0o777 == 0o700 => {
      DoctorCheck::new("work_dir", CheckLevel::Ok, "a private directory (0700)")
    },
    | _ => DoctorCheck::new("work_dir", CheckLevel::Fail, "must be a directory with mode 0700"),
  });
  let meta = database_check(&config.database_path(), checks);
  if let (Some(meta), Some(run)) = (meta, current_run) {
    checks.push(binding_check(&meta, run));
  }
}

fn database_check(db: &Path, checks: &mut Vec<DoctorCheck>) -> Option<StoredMeta> {
  match ReadOnlySnapshot::inspect(db) {
    | Ok(meta) => {
      checks.push(DoctorCheck::new("database", CheckLevel::Ok, "the schema fingerprint matches"));
      Some(meta)
    },
    | Err(StoreError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
      checks.push(DoctorCheck::new("database", CheckLevel::Warn, "not created yet"));
      None
    },
    | Err(StoreError::IncompleteWal) => {
      checks.push(DoctorCheck::new("database", CheckLevel::Fail, "nonempty WAL with empty or missing database"));
      None
    },
    | Err(_) => {
      checks.push(DoctorCheck::new("database", CheckLevel::Fail, "not a worksteal database of this schema"));
      None
    },
  }
}

fn binding_check(meta: &StoredMeta, current_run: &str) -> DoctorCheck {
  match OrcaRunBinding::decide(meta.orca_run_id.as_deref(), current_run, meta.open_launches) {
    | OrcaRunBinding::Unchanged => DoctorCheck::new("orca_run_id", CheckLevel::Ok, "matches the current run"),
    | OrcaRunBinding::Recorded => {
      DoctorCheck::new("orca_run_id", CheckLevel::Warn, "the next start records the current run")
    },
    | OrcaRunBinding::Refused => DoctorCheck::new(
      "orca_run_id",
      CheckLevel::Fail,
      format!(
        "the run changed while {} worker launches are open, {} worker stops wait for the recorded run and {} \
         identified worker stops of a previous run still hold new launches; run worksteal acknowledge-orca-run after \
         stopping the service",
        meta.open_launches, meta.open_interrupts, meta.identified_stops
      ),
    ),
  }
}

/// `launchctl list <label>` の終了コードだけを見る（読み取りのみ）。
fn launchd_check(context: &CliContext<'_>, env: &[(EnvVarName, String)]) -> DoctorCheck {
  let launchctl =
    AbsoluteProgram::fixed_or_resolve(Path::new("/bin/launchctl"), "launchctl", context.search_path.as_os_str());
  let Ok(launchctl) = launchctl else {
    return DoctorCheck::new("launchd", CheckLevel::Warn, "launchctl is not available");
  };
  match probe(launchctl, &["list", LABEL], env) {
    | ProcessOutcome::Exited { code: 0, .. } => DoctorCheck::new("launchd", CheckLevel::Ok, "the job is loaded"),
    | _ => DoctorCheck::new("launchd", CheckLevel::Warn, "the job is not loaded"),
  }
}

fn render(checks: &[DoctorCheck], json: bool) -> String {
  let worst = checks.iter().map(|check| check.level).max().unwrap_or(CheckLevel::Ok);
  let mut out = String::new();
  if json {
    out.push_str("{\"status\":");
    out.push_str(&quote(worst.as_str()));
    out.push_str(",\"checks\":[");
    for (i, check) in checks.iter().enumerate() {
      let comma = if i > 0 { "," } else { "" };
      let _ = write!(
        out,
        "{comma}{{\"name\":{},\"level\":{},\"detail\":{}}}",
        quote(&check.name),
        quote(check.level.as_str()),
        quote(&check.detail)
      );
    }
    out.push_str("]}\n");
  } else {
    for check in checks {
      let _ = writeln!(out, "{:<4} {}: {}", check.level.as_str(), check.name, check.detail);
    }
    let _ = writeln!(out, "status: {}", worst.as_str());
  }
  out
}

#[cfg(test)]
mod tests {
  use super::{CheckLevel, DoctorCheck, render, verdict};
  use crate::CliExit;

  #[test]
  fn environment_failures_outrank_configuration_violations() {
    let ok = DoctorCheck::new("a", CheckLevel::Ok, "x");
    let warn = DoctorCheck::new("b", CheckLevel::Warn, "x");
    let violation = DoctorCheck::violation("c", "CFG_X");
    let fail = DoctorCheck::new("d", CheckLevel::Fail, "x");
    assert_eq!(verdict(&[ok.clone(), warn.clone()]), CliExit::Success);
    assert_eq!(verdict(&[ok.clone(), violation.clone()]), CliExit::ConfigError);
    assert_eq!(verdict(&[violation, fail, ok]), CliExit::Environment);
    assert!(render(std::slice::from_ref(&warn), true).starts_with("{\"status\":\"warn\",\"checks\":[{\"name\":\"b\""));
    assert!(render(&[warn], false).ends_with("status: warn\n"));
  }
}
