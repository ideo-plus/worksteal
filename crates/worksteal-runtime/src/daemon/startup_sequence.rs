//! 起動の順序（設計書 §4.5）：設定 → `InstanceLock` → SQLite → 受信口の bind。各段の失敗は終了コードを持つ。

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};

use worksteal_domain::{GlobalHostBudget, Permille};

use super::{InstanceLock, ListenerSet, LoopMessage, SystemClock};
use crate::{
  ConfigErrorCode, ConfigViolation, ControlSocketServer, DryRunSink, EnvLookup, FieldPath, LocalWebhookServer,
  MetricsHttpServer, ReadOnlySnapshot, RuntimeCore, SecretValue, SocketPath, SqliteStore, StartupOutcome,
  ValidatedConfig, build_dry_run,
};

/// Webhook のスレッドとループの間の容量。
const WEBHOOK_QUEUE: usize = 64;

/// 起動の各段。設定の段（終了コード 2）は DB・ソケット・ポートに触れる前に終わる。
#[derive(Debug, Clone, Copy)]
pub struct StartupSequence;

impl StartupSequence {
  /// 1：設定の有界読込と検証。本番モードでは `orca.caller_handle` を必須にする（`CFG_MISSING_FIELD`）。
  pub fn validate(path: &Path, env: &dyn EnvLookup, dry_run: bool) -> Result<ValidatedConfig, StartupOutcome> {
    let config = StartupOutcome::validate_config(path, env)?;
    if !dry_run && config.orca().caller_handle.is_none() {
      let path = FieldPath::root().key("orca").key("caller_handle");
      let violation =
        ConfigViolation::new(ConfigErrorCode::MissingField, path, "a production daemon needs orca.caller_handle");
      return Err(StartupOutcome::config_rejected(&[violation]));
    }
    Ok(config)
  }

  /// 制御ソケットの場所（検証済みの設定なので必ずある）。
  pub fn socket_path(config: &ValidatedConfig) -> Result<SocketPath, StartupOutcome> {
    config.daemon().socket_path().ok_or_else(|| StartupOutcome::runtime_failure("socket path is unavailable", false))
  }

  /// 2：多重起動の防止（失敗は終了コード 3）。
  pub fn lock(socket: &SocketPath) -> Result<InstanceLock, StartupOutcome> {
    InstanceLock::acquire(socket.dir())
      .map_err(|_| StartupOutcome::runtime_failure("another daemon holds the instance lock", false))
  }

  /// 3：SQLite（スキーマ指紋・hydrate・`WellFormed`）。ホスト資源は最初の標本までは割当を止める上限値を置く。
  pub fn open_store(config: ValidatedConfig) -> Result<RuntimeCore<SqliteStore>, StartupOutcome> {
    let budget = blocking_budget(&config);
    StartupOutcome::open(config, budget)
  }

  /// 3'：`--dry-run` は DB を読み取り専用で読み、書き込み口を持たない核を組む。
  pub fn open_dry_run(config: ValidatedConfig) -> Result<RuntimeCore<DryRunSink>, StartupOutcome> {
    let db = PathBuf::from(&config.storage().sqlite_path);
    let (input, shell) =
      ReadOnlySnapshot::load(&db).map_err(|_| StartupOutcome::runtime_failure("the database cannot be read", false))?;
    build_dry_run(input, shell, config)
      .map_err(|_| StartupOutcome::runtime_failure("the stored state is not well formed", false))
  }

  /// `webhook.secret_env` が指す環境変数の値（未設定・空は `None`）。
  pub fn webhook_secret(config: &ValidatedConfig) -> Option<SecretValue> {
    let name = config.webhook().secret_env.as_ref()?;
    std::env::var(name.as_str()).ok().and_then(SecretValue::from_string)
  }

  /// 4：受信口の bind とスレッドの起動。制御ソケットは常に、Webhook と `/metrics` は本番モードで有効なときだけ。
  pub fn bind(
    config: &ValidatedConfig,
    socket: &SocketPath,
    inbox: &SyncSender<LoopMessage>,
    dry_run: bool,
    webhook_secret: Option<SecretValue>,
  ) -> Result<ListenerSet, StartupOutcome> {
    let failed = |reason: &str| StartupOutcome::runtime_failure(reason, true);
    let mut listeners = ListenerSet::new();
    let control = ControlSocketServer::bind(socket).map_err(|_| failed("the control socket cannot be bound"))?;
    listeners.spawn_control(control, inbox.clone()).map_err(|_| failed("the control thread cannot start"))?;
    if dry_run {
      return Ok(listeners);
    }
    let webhook = config.webhook();
    if webhook.enabled {
      let secret = webhook_secret.ok_or_else(|| failed("the webhook secret is not set"))?;
      let (sender, deliveries) = mpsc::sync_channel(WEBHOOK_QUEUE);
      let addr = SocketAddr::new(webhook.bind_addr, webhook.port);
      let server = LocalWebhookServer::bind(addr, u64::from(webhook.max_body_bytes), secret, sender, SystemClock)
        .map_err(|_| failed("the webhook port cannot be bound"))?;
      listeners
        .spawn_webhook(server, deliveries, inbox.clone())
        .map_err(|_| failed("the webhook thread cannot start"))?;
    }
    let metrics = config.metrics();
    if metrics.enabled {
      if !is_loopback(metrics.bind_addr) {
        return Err(failed("metrics.bind_addr must be a loopback address"));
      }
      let server = MetricsHttpServer::bind(SocketAddr::new(metrics.bind_addr, metrics.port), &metrics.path)
        .map_err(|_| failed("the metrics port cannot be bound"))?;
      listeners.spawn_metrics(server, inbox.clone()).map_err(|_| failed("the metrics thread cannot start"))?;
    }
    Ok(listeners)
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
