//! `polling` 節の検証済み設定。

use worksteal_domain::DurationSecs;

use super::env_reference::read_env_reference;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;
use super::{ConfigErrorCode, PollingAuthSource};

const KEYS: &[&str] =
  &["enabled", "interval_sec", "timeout_sec", "backoff_initial_sec", "backoff_max_sec", "auth_source", "token_env"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthKind {
  GhCli,
  TokenEnv,
}

/// 定期 GraphQL ポーリングの設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PollingSettings {
  /// ポーリングを行うか。
  pub enabled: bool,
  /// ポーリング周期（`10..=3600` 秒）。
  pub interval_sec: DurationSecs,
  /// 1 回のタイムアウト（`5..=300` 秒、`interval_sec` 未満）。
  pub timeout_sec: DurationSecs,
  /// 失敗時バックオフの初期値（`1..=600` 秒）。
  pub backoff_initial_sec: DurationSecs,
  /// 失敗時バックオフの上限（`backoff_initial_sec..=3600` 秒）。
  pub backoff_max_sec: DurationSecs,
  /// 資格情報の取得元。
  pub auth: PollingAuthSource,
}

impl PollingSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "polling", KEYS);
    let enabled = section.boolean(ctx, "enabled", true);
    let interval = section.integer(ctx, "interval_sec", IntSpec { min: 10, max: 3600, default: Some(60) });
    let timeout = section.integer(ctx, "timeout_sec", IntSpec { min: 5, max: 300, default: Some(30) });
    let initial = section.integer(ctx, "backoff_initial_sec", IntSpec { min: 1, max: 600, default: Some(15) });
    let max = section.integer(ctx, "backoff_max_sec", IntSpec { min: 1, max: 3600, default: Some(600) });
    let kinds = [("gh_cli", AuthKind::GhCli), ("token_env", AuthKind::TokenEnv)];
    let kind = section.choice(ctx, "auth_source", AuthKind::GhCli, &kinds);
    let token_env = read_env_reference(ctx, &section, "token_env", kind == Some(AuthKind::TokenEnv));
    let mut consistent = true;
    if let (Some(timeout), Some(interval)) = (timeout, interval)
      && timeout >= interval
    {
      consistent = false;
      let message = format!("timeout_sec ({timeout}) must be less than interval_sec ({interval})");
      ctx.reject(ConfigErrorCode::Inconsistent, section.path("timeout_sec"), message);
    }
    if let (Some(initial), Some(max)) = (initial, max)
      && max < initial
    {
      consistent = false;
      let message = format!("backoff_max_sec ({max}) must be at least backoff_initial_sec ({initial})");
      ctx.reject(ConfigErrorCode::Inconsistent, section.path("backoff_max_sec"), message);
    }
    let (interval, timeout, initial, max) = (interval?, timeout?, initial?, max?);
    let auth = match (kind?, token_env?) {
      | (AuthKind::TokenEnv, Some(name)) => PollingAuthSource::TokenEnv(name),
      | _ => PollingAuthSource::GhCli,
    };
    consistent.then_some(Self {
      enabled: enabled?,
      interval_sec: DurationSecs::new(interval),
      timeout_sec: DurationSecs::new(timeout),
      backoff_initial_sec: DurationSecs::new(initial),
      backoff_max_sec: DurationSecs::new(max),
      auth,
    })
  }
}
