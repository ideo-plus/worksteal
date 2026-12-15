//! 起動の順序（設計書 §4.5）：設定 → `InstanceLock` → SQLite → 受信口の bind。各段の失敗は終了コードを持つ。

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::mpsc::{self, SyncSender};

use worksteal_domain::{GlobalHostBudget, Permille};

use super::{DatabasePresence, InstanceLock, ListenerSet, LoopMessage, ShutdownPlan, SystemClock};
use crate::{
  ConfigErrorCode, ConfigViolation, ControlSocketServer, DaemonEffects, DryRunSink, EnvLookup, FieldPath,
  HydrationInput, LocalWebhookServer, MetricsHttpServer, OrcaRunBinding, ReadOnlySnapshot, RuntimeCore, SecretValue,
  ShellRecords, SocketPath, SqliteStore, StartupOutcome, StoreError, ValidatedConfig, build_dry_run,
};

/// bind の途中で失敗したときに、起動済みの受信口の終了を待つ上限。
const BIND_ROLLBACK: std::time::Duration = std::time::Duration::from_secs(1);

/// Webhook のスレッドとループの間の容量。
const WEBHOOK_QUEUE: usize = 64;

/// 起動の各段。設定の段（終了コード 2）は DB・ソケット・ポートに触れる前に終わる。
#[derive(Debug, Clone, Copy)]
pub struct StartupSequence;

impl StartupSequence {
  /// 1：設定の有界読込と検証。副作用の段階は CLI の指定と設定の `daemon.effects` の厳しい方（REV46-001）。
  /// 段階ごとの前提（`prerequisite_violations`）も確かめる。どれも終了コード 2 で、DB・ソケット・Orca に触れる前に
  /// 止まる。返す段階は合成した値。
  pub fn validate(
    path: &Path,
    env: &dyn EnvLookup,
    cli: DaemonEffects,
  ) -> Result<(ValidatedConfig, DaemonEffects), StartupOutcome> {
    Self::admit(StartupOutcome::validate_config(path, env)?, cli)
  }

  /// 検証済みの設定に段階の合成と前提の検査を行う（`validate` の後半）。
  pub fn admit(
    config: ValidatedConfig,
    cli: DaemonEffects,
  ) -> Result<(ValidatedConfig, DaemonEffects), StartupOutcome> {
    let effects = cli.stricter(config.daemon().effects);
    let violations = Self::prerequisite_violations(&config, effects);
    if !violations.is_empty() {
      return Err(StartupOutcome::config_rejected(&violations));
    }
    Ok((config, effects))
  }

  /// 段階ごとの前提：本番は受信口と Orca の前提、観測モードは受信口の前提（`/metrics` を開くため）だけ、dry-run は
  /// 無し（制御ソケットしか開かない）。
  pub fn prerequisite_violations(config: &ValidatedConfig, effects: DaemonEffects) -> Vec<ConfigViolation> {
    match effects {
      | DaemonEffects::Production => Self::production_violations(config),
      | DaemonEffects::Observe => listener_violations(config),
      | DaemonEffects::DryRun => Vec::new(),
    }
  }

  /// 本番モードの前提のうち設定だけで判定できるもの（REV46-007）。起動時と、本番のポートを組み直す再読込の
  /// 両方で使う：`orca.caller_handle` がある、`metrics.bind_addr` がループバック、全リポジトリの
  /// `allowed_agents` の先頭が同じ、`daemon.work_dir`・`orca.start_gate_command`・`local_clone_path` が絶対パス。
  pub fn production_violations(config: &ValidatedConfig) -> Vec<ConfigViolation> {
    let mut violations = listener_violations(config);
    violations.extend(orca_violations(config));
    violations
  }

  /// 制御ソケットの場所（検証済みの設定なので必ずある）。段階ごとに別名のソケットを使う（REV46-005）。
  pub fn socket_path(config: &ValidatedConfig, effects: DaemonEffects) -> Result<SocketPath, StartupOutcome> {
    config
      .daemon()
      .socket_path_for(effects)
      .ok_or_else(|| StartupOutcome::runtime_failure("socket_path_unavailable", "socket path is unavailable", false))
  }

  /// 2：多重起動の防止（ソケットと同じモードのロック。失敗は終了コード 3）。置き場の検査もここで行う。
  pub fn lock(socket: &SocketPath) -> Result<InstanceLock, StartupOutcome> {
    InstanceLock::acquire(socket).map_err(|error| match error.kind() {
      | std::io::ErrorKind::WouldBlock => {
        StartupOutcome::runtime_failure("instance_locked", "another daemon holds the instance lock", false)
      },
      | _ => StartupOutcome::runtime_failure("work_dir_unsafe", "work_dir is not a private directory", false),
    })
  }

  /// 3：SQLite（スキーマ指紋・hydrate・`WellFormed`）。ホスト資源は最初の標本までは割当を止める上限値を置く。
  pub fn open_store(config: ValidatedConfig) -> Result<RuntimeCore<SqliteStore>, StartupOutcome> {
    let store = StartupOutcome::open_database(&config)?;
    Self::hydrate(config, store)
  }

  /// 3a：本番の起動で、開いた DB を hydrate する前に Orca の Run を照合する（REV46-006）。
  pub fn hydrate(config: ValidatedConfig, store: SqliteStore) -> Result<RuntimeCore<SqliteStore>, StartupOutcome> {
    let budget = blocking_budget(&config);
    StartupOutcome::hydrate(config, store, budget)
  }

  /// 3b：記録済みの Orca の Run と `orca run-current` の Run を照合する。記録済みの Run と異なれば未完了起動の
  /// 有無にかかわらず終了コード 3 で止める（REV46-006・REV31-003）。止めた後の回復は `worksteal acknowledge-orca-run`。
  pub fn bind_orca_run(store: &mut SqliteStore, current_run: &str) -> Result<OrcaRunBinding, StartupOutcome> {
    let binding = store.bind_orca_run(current_run).map_err(|_| {
      StartupOutcome::runtime_failure("orca_run_unrecorded", "the orca run cannot be recorded in the database", true)
    })?;
    if binding.admits() {
      Ok(binding)
    } else {
      let counts = store.stored_meta().ok().map(|meta| (meta.open_interrupts, meta.identified_stops));
      Err(StartupOutcome::orca_run_changed(counts))
    }
  }

  /// 3'：計画の核（dry-run・観測モード・`status --offline`）は DB を読み取り専用で読み、書き込み口を持たない核を組む。
  /// DB がまだ無ければ、何も作らずに空の初期状態から組む（`DatabasePresence::Absent`）。
  pub fn open_planning(config: ValidatedConfig) -> Result<(RuntimeCore<DryRunSink>, DatabasePresence), StartupOutcome> {
    let db = config.database_path();
    let unreadable = |error| match error {
      | StoreError::IncompleteWal => StartupOutcome::incomplete_wal(),
      | _ => StartupOutcome::runtime_failure("database_unreadable", "the database cannot be read", false),
    };
    let (input, shell, presence) = match ReadOnlySnapshot::load_if_present(&db).map_err(unreadable)? {
      | Some((input, shell)) => (input, shell, DatabasePresence::Present),
      | None => (HydrationInput::empty().map_err(unreadable)?, ShellRecords::default(), DatabasePresence::Absent),
    };
    let core = build_dry_run(input, shell, config)
      .map_err(|_| StartupOutcome::runtime_failure("state_malformed", "the stored state is not well formed", false))?;
    Ok((core, presence))
  }

  /// `webhook.secret_env` が指す環境変数の値（未設定・空は `None`）。
  pub fn webhook_secret(config: &ValidatedConfig) -> Option<SecretValue> {
    let name = config.webhook().secret_env.as_ref()?;
    std::env::var(name.as_str()).ok().and_then(SecretValue::from_string)
  }

  /// 4：受信口の bind とスレッドの起動。制御ソケットは常に、`/metrics` は本番と観測モードで、Webhook は本番だけで
  /// 有効なときに開く（観測モードは受けた配送を永続化しないので、GitHub に 202 を返さない）。
  /// 途中で失敗したら、起動済みの受信口を止めて（制御ソケットのファイルも消して）から返す（REV46-008）。
  pub fn bind(
    config: &ValidatedConfig,
    socket: &SocketPath,
    inbox: &SyncSender<LoopMessage>,
    effects: DaemonEffects,
    webhook_secret: Option<SecretValue>,
  ) -> Result<ListenerSet, StartupOutcome> {
    let mut listeners = ListenerSet::new();
    match bind_into(&mut listeners, config, socket, inbox, effects, webhook_secret) {
      | Ok(()) => Ok(listeners),
      | Err((code, reason)) => {
        let _ = listeners.stop(&ShutdownPlan::within(BIND_ROLLBACK));
        Err(StartupOutcome::runtime_failure(code, reason, true))
      },
    }
  }
}

type BindFailure = (&'static str, &'static str);

type Reject<'a> = dyn FnMut(ConfigErrorCode, FieldPath, &str) + 'a;

/// 受信口の前提（本番と観測モード）：`metrics.bind_addr` がループバック、`daemon.work_dir` が絶対パス。
fn listener_violations(config: &ValidatedConfig) -> Vec<ConfigViolation> {
  let mut violations = Vec::new();
  let reject: &mut Reject<'_> =
    &mut |code, path: FieldPath, message: &str| violations.push(ConfigViolation::new(code, path, message));
  let metrics = config.metrics();
  if metrics.enabled && !is_loopback(metrics.bind_addr) {
    let path = FieldPath::root().key("metrics").key("bind_addr");
    reject(ConfigErrorCode::ForbiddenValue, path, "metrics.bind_addr must be a loopback address");
  }
  if !Path::new(&config.daemon().work_dir).is_absolute() {
    reject(ConfigErrorCode::ForbiddenValue, FieldPath::root().key("daemon").key("work_dir"), "must be absolute");
  }
  violations
}

/// Orca の前提（本番だけ）：`orca.caller_handle` がある、`orca.start_gate_command`・`local_clone_path` が絶対パス、
/// 全リポジトリの `allowed_agents` の先頭が同じ。
fn orca_violations(config: &ValidatedConfig) -> Vec<ConfigViolation> {
  let mut violations = Vec::new();
  let reject: &mut Reject<'_> =
    &mut |code, path: FieldPath, message: &str| violations.push(ConfigViolation::new(code, path, message));
  if config.orca().caller_handle.is_none() {
    let path = FieldPath::root().key("orca").key("caller_handle");
    reject(ConfigErrorCode::MissingField, path, "a production daemon needs orca.caller_handle");
  }
  if config.orca().start_gate_command.as_deref().is_some_and(|command| !Path::new(command).is_absolute()) {
    let path = FieldPath::root().key("orca").key("start_gate_command");
    reject(ConfigErrorCode::ForbiddenValue, path, "must be an absolute path");
  }
  let first = config.repositories().first().and_then(|repo| repo.allowed_agents.first());
  for (i, repo) in config.repositories().iter().enumerate() {
    let base = FieldPath::root().key("repositories").index(i);
    if !Path::new(&repo.local_clone_path).is_absolute() {
      reject(ConfigErrorCode::ForbiddenValue, base.key("local_clone_path"), "must be an absolute path");
    }
    if repo.allowed_agents.first() != first {
      let message = "every repository must list the same first allowed_agents entry";
      reject(ConfigErrorCode::Inconsistent, base.key("allowed_agents"), message);
    }
  }
  violations
}

fn bind_into(
  listeners: &mut ListenerSet,
  config: &ValidatedConfig,
  socket: &SocketPath,
  inbox: &SyncSender<LoopMessage>,
  effects: DaemonEffects,
  webhook_secret: Option<SecretValue>,
) -> Result<(), BindFailure> {
  let control =
    ControlSocketServer::bind(socket).map_err(|_| ("control_bind_failed", "the control socket cannot be bound"))?;
  listeners
    .spawn_control(control, inbox.clone())
    .map_err(|_| ("listener_spawn_failed", "the control thread cannot start"))?;
  if effects == DaemonEffects::DryRun {
    return Ok(());
  }
  let webhook = config.webhook();
  if webhook.enabled && effects == DaemonEffects::Production {
    let secret = webhook_secret.ok_or(("webhook_secret_missing", "the webhook secret is not set"))?;
    let (sender, deliveries) = mpsc::sync_channel(WEBHOOK_QUEUE);
    let addr = SocketAddr::new(webhook.bind_addr, webhook.port);
    let server = LocalWebhookServer::bind(addr, u64::from(webhook.max_body_bytes), secret, sender, SystemClock)
      .map_err(|_| ("webhook_bind_failed", "the webhook port cannot be bound"))?;
    listeners
      .spawn_webhook(server, deliveries, inbox.clone())
      .map_err(|_| ("listener_spawn_failed", "the webhook thread cannot start"))?;
  }
  let metrics = config.metrics();
  if metrics.enabled {
    let server = MetricsHttpServer::bind(SocketAddr::new(metrics.bind_addr, metrics.port), &metrics.path)
      .map_err(|_| ("metrics_bind_failed", "the metrics port cannot be bound"))?;
    listeners
      .spawn_metrics(server, inbox.clone())
      .map_err(|_| ("listener_spawn_failed", "the metrics thread cannot start"))?;
  }
  Ok(())
}

impl StartupSequence {
  /// `metrics.bind_addr` がループバックでないか（起動時に `MetricsNonLoopback` をログに出す判定）。
  pub fn metrics_non_loopback(config: &ValidatedConfig) -> bool {
    config.metrics().enabled && !is_loopback(config.metrics().bind_addr)
  }
}

const fn is_loopback(addr: IpAddr) -> bool {
  addr.is_loopback()
}

/// 最初のホスト資源の標本が来るまで割当を止める予算（`kern.num_files` 比を上限値にする）。
fn blocking_budget(config: &ValidatedConfig) -> GlobalHostBudget {
  let limits = config.global_limits();
  GlobalHostBudget {
    kern_num_files_ratio_permille: Permille::new(Permille::MAX).unwrap_or(limits.max_kern_num_files_ratio),
    max_kern_num_files_permille: limits.max_kern_num_files_ratio,
    active_lean_builds: 0,
    max_lean_builds: u16::from(limits.max_concurrent_lean_builds),
    active_apalache_runs: 0,
    max_apalache_runs: u16::from(limits.max_concurrent_apalache_runs),
  }
}
