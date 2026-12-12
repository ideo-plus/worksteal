//! `worksteal.yaml` のバイト列から全フィールド検証済みの設定を組み立てるパイプライン。
//!
//! バイト上限 → UTF-8 → イベント事前走査 → 型付き検証 → 項目間検証の順に進み、
//! 致命的でない違反はすべて集めてから `ConfigReport` として返す。

use super::mapping_reader::{IntSpec, MappingReader};
use super::repository_set::read_repositories;
use super::validation_context::ValidationContext;
use super::yaml_prescan::prescan;
use super::{
  ConfigErrorCode, ConfigHash, ConfigReport, ConfigViolation, DaemonSettings, EnvLookup, FieldPath,
  GlobalLimitsSettings, MetricsSettings, OrcaSettings, PollingSettings, RepositorySettings, StorageSettings,
  WebhookSettings,
};

const ROOT_KEYS: &[&str] =
  &["schema_version", "daemon", "global_limits", "storage", "webhook", "polling", "metrics", "orca", "repositories"];

/// 検証に合格した設定と、その正規形のハッシュ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedConfig {
  daemon: DaemonSettings,
  global_limits: GlobalLimitsSettings,
  storage: StorageSettings,
  webhook: WebhookSettings,
  polling: PollingSettings,
  metrics: MetricsSettings,
  orca: OrcaSettings,
  repositories: Vec<RepositorySettings>,
  canonical: Vec<(String, String)>,
  config_hash: ConfigHash,
}

impl ValidatedConfig {
  /// YAML のバイト列を検証する。違反が 1 件でもあれば全違反を `Err` で返す。
  pub fn from_yaml(input: &[u8], env: &dyn EnvLookup) -> Result<Self, ConfigReport> {
    let (root, duplicate_keys) = prescan(input)?;
    let mut ctx = ValidationContext::new(env, duplicate_keys);
    let reader = MappingReader::open(&mut ctx, Some(&root), FieldPath::root(), ROOT_KEYS);
    let schema = reader.integer(&mut ctx, "schema_version", IntSpec { min: 1, max: 1, default: None });
    let daemon = DaemonSettings::read(&mut ctx, &reader);
    let global_limits = GlobalLimitsSettings::read(&mut ctx, &reader);
    let storage = StorageSettings::read(&mut ctx, &reader);
    let webhook = WebhookSettings::read(&mut ctx, &reader);
    let polling = PollingSettings::read(&mut ctx, &reader);
    let metrics = MetricsSettings::read(&mut ctx, &reader);
    let orca = OrcaSettings::read(&mut ctx, &reader);
    let repositories = read_repositories(&mut ctx, &reader);
    check_endpoints(&mut ctx);
    let canonical = ctx.finish().map_err(ConfigReport::new)?;
    let (Some(_), Some(daemon), Some(global_limits), Some(storage), Some(webhook), Some(polling), Some(metrics)) =
      (schema, daemon, global_limits, storage, webhook, polling, metrics)
    else {
      return Err(unreported());
    };
    let (Some(orca), Some(repositories)) = (orca, repositories) else { return Err(unreported()) };
    let config_hash = ConfigHash::of_entries(&canonical);
    Ok(Self { daemon, global_limits, storage, webhook, polling, metrics, orca, repositories, canonical, config_hash })
  }

  /// `daemon` 節を返す。
  pub const fn daemon(&self) -> &DaemonSettings {
    &self.daemon
  }

  /// `global_limits` 節を返す。
  pub const fn global_limits(&self) -> &GlobalLimitsSettings {
    &self.global_limits
  }

  /// `storage` 節を返す。
  pub const fn storage(&self) -> &StorageSettings {
    &self.storage
  }

  /// 相対の SQLite パスは launchd と同じ作業ディレクトリを基準に解決する。
  pub fn database_path(&self) -> std::path::PathBuf {
    std::path::Path::new(&self.daemon.work_dir).join(&self.storage.sqlite_path)
  }

  /// `webhook` 節を返す。
  pub const fn webhook(&self) -> &WebhookSettings {
    &self.webhook
  }

  /// `polling` 節を返す。
  pub const fn polling(&self) -> &PollingSettings {
    &self.polling
  }

  /// `metrics` 節を返す。
  pub const fn metrics(&self) -> &MetricsSettings {
    &self.metrics
  }

  /// `orca` 節を返す。
  pub const fn orca(&self) -> &OrcaSettings {
    &self.orca
  }

  /// `repositories` を記述順で返す。
  pub fn repositories(&self) -> &[RepositorySettings] {
    &self.repositories
  }

  /// 既定値適用後の全フィールドの正規形に対する SHA-256 を返す。
  pub const fn config_hash(&self) -> ConfigHash {
    self.config_hash
  }

  /// `(フィールドパス, 正規化値)` の列を記述順で返す。
  pub(crate) fn canonical_entries(&self) -> &[(String, String)] {
    &self.canonical
  }
}

/// 節の他のフィールドが不正でも、検証に合格した値どうしで節をまたぐ整合を検査する。
fn check_endpoints(ctx: &mut ValidationContext<'_>) {
  let field = |section: &str, key: &str| FieldPath::root().key(section).key(key);
  let webhook_port = ctx.recorded(&field("webhook", "port")).map(str::to_string);
  let metrics_port = ctx.recorded(&field("metrics", "port")).map(str::to_string);
  if let (Some(webhook), Some(metrics)) = (webhook_port, metrics_port)
    && webhook == metrics
  {
    let message = "metrics.port collides with webhook.port";
    ctx.reject(ConfigErrorCode::PortConflict, field("metrics", "port"), message);
  }
  let disabled = |ctx: &ValidationContext<'_>, section: &str| ctx.recorded(&field(section, "enabled")) == Some("false");
  if disabled(ctx, "webhook") && disabled(ctx, "polling") {
    let message = "webhook and polling must not both be disabled; no GitHub observation path would remain";
    ctx.reject(ConfigErrorCode::Inconsistent, field("polling", "enabled"), message);
  }
}

fn unreported() -> ConfigReport {
  let message = "a field was rejected without a recorded violation";
  ConfigReport::new(vec![ConfigViolation::new(ConfigErrorCode::Inconsistent, FieldPath::root(), message)])
}
