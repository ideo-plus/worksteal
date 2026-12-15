//! 本番の 5 ポート（`gh`・`orca`・`git`・`sysctl`/`lsof`/`heavy-queue`・担当 Orca Bot への連絡）を検証済みの設定から組む。

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{DaemonPorts, StartupSequence, SystemClock};
use crate::{
  AbsoluteProgram, ChildWorktreeLayout, ConfigErrorCode, ConfigViolation, EnvVarName, FieldPath, GitHubGraphQlAdapter,
  GitWorktreeAdapter, HostBudgetMonitor, LabelPolicy, LieutenantNotifier, OrcaCaller, OrcaCliAdapter,
  PollingAuthSource, PortBundle, RateLimitWindow, RepoDisplayNames, RepoId, SecretValue, SocketPath, StartGateClient,
  ValidatedConfig, WorktreePath,
};

/// ゲートを設定していないときの、呼ばれない起動前判定の置き場（`is_gated` が偽なら使われない）。
const UNUSED_GATE: &str = "/usr/bin/false";

/// 組み上がった本番のポート。`bundle` でループに貸す。再読込では、起動時に確かめた呼び出し元ハンドルと Run
/// （`OrcaCaller`）を引き継いで、新しい設定から組み直す（`run-current` はやり直さない。REV46-002）。
pub struct ProductionPorts {
  github: GitHubGraphQlAdapter<SystemClock>,
  orca: OrcaCliAdapter,
  git: GitWorktreeAdapter,
  host: HostBudgetMonitor,
  notifier: LieutenantNotifier,
  origin: Origin,
  names: Option<GateNames>,
}

/// 起動前ゲートの表示名と、それで解決できた `orca_repo_id` の集合。
type GateNames = (RepoDisplayNames, BTreeSet<String>);

/// 再読込で前のポートから引き継ぐ観測の状態。
#[derive(Clone, Default)]
struct Carried {
  /// GitHub の `rateLimit` の窓と冷却期限（RR46-004）。
  rate: RateLimitWindow,
  /// 起動前ゲートの表示名と、それを引いた `orca_repo_id` の集合（RR46-009）。
  names: Option<GateNames>,
}

/// 組み直しに要る、設定以外の材料。
#[derive(Clone)]
struct Origin {
  caller: OrcaCaller,
  socket: SocketPath,
  search: OsString,
  home: Option<String>,
}

impl ProductionPorts {
  /// 外部コマンドを `PATH` から絶対パスに固定し、`orca run-current` で呼び出し元ハンドルと Run を確かめてから組む。
  /// 失敗は固定の理由（標準出力・標準エラーや秘密を含めない）で返す。
  pub fn assemble(config: &ValidatedConfig, socket: &SocketPath) -> Result<Self, &'static str> {
    let search = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var("HOME").ok();
    Self::assemble_with(config, socket, &search, home)
  }

  /// `assemble` の本体。`PATH` と `HOME` を引数で受ける（試験は偽のコマンドを置いた検索パスを渡す）。
  pub fn assemble_with(
    config: &ValidatedConfig,
    socket: &SocketPath,
    search: &OsStr,
    home: Option<String>,
  ) -> Result<Self, &'static str> {
    shared_agent(config)?;
    let env = child_env(search, home.as_deref());
    let orca = AbsoluteProgram::resolve("orca", search).map_err(|_| "a required command is not on PATH")?;
    let caller = orca_caller(config, orca, &env)?;
    let origin = Origin { caller, socket: socket.clone(), search: search.to_os_string(), home };
    Self::build(config, origin, Carried::default())
  }

  /// `orca run-current` で確かめた Run（起動時に DB の記録と照合する。REV46-006）。
  pub fn orca_run_id(&self) -> &str {
    self.origin.caller.run_id().unwrap_or_default()
  }

  /// 引き継いだ `origin`・観測の状態と設定から組む（起動と再読込の共通部分。Orca の Run は確かめ直さない）。
  fn build(config: &ValidatedConfig, origin: Origin, carried: Carried) -> Result<Self, &'static str> {
    let Origin { caller, socket, search, home } = origin.clone();
    let search = search.as_os_str();
    let env = child_env(search, home.as_deref());
    let resolve = |name: &str| AbsoluteProgram::resolve(name, search).map_err(|_| "a required command is not on PATH");
    let agent = shared_agent(config)?;
    let work_dir = socket.dir().to_path_buf();
    let (lsof, sysctl, worksteal) = fixed_programs(search)?;
    let parts = Parts {
      git: GitWorktreeAdapter::new(resolve("git")?, lsof.clone(), env.clone(), work_dir.clone(), worksteal)
        .map_err(|_| "work_dir must be an absolute path")?,
      github: GitHubGraphQlAdapter::new(
        resolve("gh")?,
        token(config)?,
        home.clone(),
        Duration::from_secs(config.polling().timeout_sec.get()),
        config.polling().backoff_initial_sec,
        SystemClock,
      )
      .with_rate_window(carried.rate),
      notifier: LieutenantNotifier::new(Some(caller.clone()), Box::new(std::io::stdout())),
      gate: start_gate(config, &env)?,
      orca: Vec::new(),
    };
    let names = gate_names(config, &caller, carried.names)?;
    let parts = register_repositories(config, names.as_ref().map(|(names, _)| names), &work_dir, parts)?;
    let mut orca = OrcaCliAdapter::new(caller, parts.gate, agent)
      .map_err(|_| "the orca adapter cannot be built")?
      .with_control_socket(socket);
    for (repo, layout) in parts.orca {
      orca = orca.with_repo(repo, layout);
    }
    let host = host_monitor(config, (sysctl, lsof), env, home.as_deref(), search)?;
    Ok(Self { github: parts.github, orca, git: parts.git, host, notifier: parts.notifier, origin, names })
  }
}

impl DaemonPorts for ProductionPorts {
  fn bundle(&mut self) -> PortBundle<'_> {
    PortBundle {
      github: &mut self.github,
      orca: &mut self.orca,
      git: &mut self.git,
      host: &mut self.host,
      notifier: &mut self.notifier,
    }
  }

  /// 本番の前提（起動時と同じ `production_violations`）を確かめてから、新しい設定で全ポートを組み直す。
  fn rebuild(&self, config: &ValidatedConfig) -> Result<Option<Self>, ConfigViolation> {
    if let Some(violation) = StartupSequence::production_violations(config).into_iter().next() {
      return Err(violation);
    }
    let carried = Carried { rate: self.github.rate_limit_window().clone(), names: self.names.clone() };
    Self::build(config, self.origin.clone(), carried)
      .map(Some)
      .map_err(|why| ConfigViolation::new(ConfigErrorCode::Inconsistent, FieldPath::root(), why))
  }
}

/// リポジトリごとの登録を待つ部品。
struct Parts {
  git: GitWorktreeAdapter,
  github: GitHubGraphQlAdapter<SystemClock>,
  notifier: LieutenantNotifier,
  gate: StartGateClient,
  orca: Vec<(RepoId, ChildWorktreeLayout)>,
}

/// `OrcaCliAdapter` は 1 つのエージェントで起動するので、全リポジトリの `allowed_agents` の先頭が同じであることを
/// 求める（違えば起動しない。リポジトリごとのエージェントは別途設計する）。
fn shared_agent(config: &ValidatedConfig) -> Result<&str, &'static str> {
  let mut agents = config.repositories().iter().map(|r| r.allowed_agents.first().map(String::as_str));
  let first = agents.next().flatten().ok_or("no allowed agent")?;
  if agents.any(|agent| agent != Some(first)) {
    return Err("every repository must list the same first allowed_agents entry");
  }
  Ok(first)
}

/// `lsof`・`sysctl`（macOS の固定の場所、なければ検索パス）と、防護スクリプトが呼ぶ自分自身の実行ファイル。
pub(super) fn fixed_programs(search: &OsStr) -> Result<(AbsoluteProgram, AbsoluteProgram, PathBuf), &'static str> {
  let locate = |fixed: &str, name: &str| AbsoluteProgram::fixed_or_resolve(Path::new(fixed), name, search);
  let lsof = locate(HostBudgetMonitor::LSOF_PATH, "lsof").map_err(|_| "lsof is unavailable")?;
  let sysctl = locate(HostBudgetMonitor::SYSCTL_PATH, "sysctl").map_err(|_| "sysctl is unavailable")?;
  let worksteal = std::env::current_exe().map_err(|_| "the worksteal binary path is unknown")?;
  Ok((lsof, sysctl, worksteal))
}

/// 呼び出し元ハンドルで `run-current` を呼び、今の Run を使う（Run がなければ起動しない）。
fn orca_caller(
  config: &ValidatedConfig,
  program: AbsoluteProgram,
  env: &[(EnvVarName, String)],
) -> Result<OrcaCaller, &'static str> {
  let handle = config.orca().caller_handle.as_deref().ok_or("orca.caller_handle is not set")?;
  let caller = OrcaCaller::new(program, handle, env.to_vec()).map_err(|_| "orca.caller_handle is invalid")?;
  let run = caller.current_run_id().map_err(|_| "orca run-current failed for orca.caller_handle")?;
  caller.with_run(&run.ok_or("orca.caller_handle has no current run")?).map_err(|_| "invalid run id")
}

/// 起動前ゲートの表示名。ゲートを設定していなければ引かない。前に引いた表示名がすべてのリポジトリを覆っていれば
/// 引き継ぎ、新しいリポジトリがあるときだけ `orca repo list` を呼ぶ（RR46-009）。覆った集合には一覧で解決できた
/// `orca_repo_id` だけを入れ、解決できなかったリポジトリは次の再読込で引き直す（解決するまでゲートは拒否する）。
fn gate_names(
  config: &ValidatedConfig,
  caller: &OrcaCaller,
  carried: Option<GateNames>,
) -> Result<Option<GateNames>, &'static str> {
  if config.orca().start_gate_command.is_none() {
    return Ok(None);
  }
  let ids: BTreeSet<String> = config.repositories().iter().map(|s| s.orca_repo_id.clone()).collect();
  if let Some((names, covered)) = carried
    && ids.is_subset(&covered)
  {
    return Ok(Some((names, covered)));
  }
  let names = RepoDisplayNames::load(caller).map_err(|_| "orca repo list failed")?;
  let resolved = ids.into_iter().filter(|id| names.display_name(id).is_some()).collect();
  Ok(Some((names, resolved)))
}

/// 各リポジトリの子作業ツリーの置き場・ラベル方針・連絡の経路・起動前ゲートの表示名を登録する。
fn register_repositories(
  config: &ValidatedConfig,
  names: Option<&RepoDisplayNames>,
  work_dir: &Path,
  mut parts: Parts,
) -> Result<Parts, &'static str> {
  if let Some(names) = names {
    parts.gate = parts.gate.with_display_names(names.clone());
  }
  for settings in config.repositories() {
    let repo = RepoId::parse(&settings.repo).map_err(|_| "invalid repository")?;
    let prefix = &settings.worktree.child_worktree_prefix;
    let layout = layout(work_dir, &settings.local_clone_path, &settings.orca_repo_id, prefix)?;
    parts.git = parts.git.with_repo(repo.clone(), layout.clone());
    parts.github = parts.github.with_label_policy(repo.clone(), LabelPolicy::from_settings(&settings.priority));
    parts.notifier = parts.notifier.with_channel(repo.clone(), settings.escalation.channel);
    if let Some(names) = names {
      parts.gate = parts.gate.with_repo(repo.clone(), &settings.orca_repo_id, names);
    }
    parts.orca.push((repo, layout));
  }
  Ok(parts)
}

/// 子プロセスへ渡す環境変数の許可リスト（`PATH` と `HOME` だけ）。
pub(super) fn child_env(search: &OsStr, home: Option<&str>) -> Vec<(EnvVarName, String)> {
  let path = search.to_str().map(str::to_string);
  [("PATH", path), ("HOME", home.map(str::to_string))]
    .into_iter()
    .filter_map(|(name, value)| Some((EnvVarName::parse(name)?, value?)))
    .collect()
}

fn start_gate(config: &ValidatedConfig, env: &[(EnvVarName, String)]) -> Result<StartGateClient, &'static str> {
  let command = config.orca().start_gate_command.as_deref().unwrap_or(UNUSED_GATE);
  let program = AbsoluteProgram::new(Path::new(command)).map_err(|_| "orca.start_gate_command must be absolute")?;
  Ok(StartGateClient::new(program, env.to_vec()))
}

pub(super) fn token(config: &ValidatedConfig) -> Result<Option<SecretValue>, &'static str> {
  match &config.polling().auth {
    | PollingAuthSource::GhCli => Ok(None),
    | PollingAuthSource::TokenEnv(name) => {
      let value = std::env::var(name.as_str()).map_err(|_| "polling.token_env is not set")?;
      SecretValue::from_string(value).map(Some).ok_or("polling.token_env is empty")
    },
  }
}

/// 子作業ツリーは `<work_dir>/worktrees/<orca_repo_id>/` に置く。
fn layout(work_dir: &Path, clone: &str, orca_repo_id: &str, prefix: &str) -> Result<ChildWorktreeLayout, &'static str> {
  let clone = WorktreePath::parse(Path::new(clone)).map_err(|_| "local_clone_path must be absolute")?;
  let root =
    WorktreePath::parse(&work_dir.join("worktrees").join(orca_repo_id)).map_err(|_| "invalid worktree root")?;
  ChildWorktreeLayout::new(clone, root, prefix).map_err(|_| "invalid child_worktree_prefix")
}

/// `heavy_queue.binary_path` は絶対パスならそのまま、名前だけなら検索パスから引く（既定は `heavy-queue`）。
pub(super) fn host_monitor(
  config: &ValidatedConfig,
  (sysctl, lsof): (AbsoluteProgram, AbsoluteProgram),
  env: Vec<(EnvVarName, String)>,
  home: Option<&str>,
  search: &OsStr,
) -> Result<HostBudgetMonitor, &'static str> {
  let monitor = HostBudgetMonitor::new(sysctl, lsof, env);
  let heavy = &config.global_limits().heavy_queue;
  if !heavy.enabled {
    return Ok(monitor);
  }
  let program = AbsoluteProgram::new(Path::new(&heavy.binary_path))
    .or_else(|_| AbsoluteProgram::resolve(&heavy.binary_path, search))
    .map_err(|_| "heavy_queue.binary_path is invalid")?;
  let queue = HostBudgetMonitor::default_queue_dir(
    std::env::var("HEAVY_QUEUE_DIR").ok().as_deref(),
    std::env::var("FRAKTOR_CHECK_PR_QUEUE_DIR").ok().as_deref(),
    &PathBuf::from(home.unwrap_or("/")),
  );
  Ok(monitor.with_heavy_queue(program, queue, Duration::from_secs(heavy.status_timeout_sec.get())))
}

impl core::fmt::Debug for ProductionPorts {
  fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
    f.debug_struct("ProductionPorts").finish_non_exhaustive()
  }
}
