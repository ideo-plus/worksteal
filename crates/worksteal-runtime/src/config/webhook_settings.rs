//! `webhook` 節の検証済み設定。

use std::net::IpAddr;

use super::EnvVarName;
use super::env_reference::read_env_reference;
use super::ip_address_field::read_ip_address;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["enabled", "bind_addr", "port", "secret_env", "max_body_bytes", "orca_forward_source"];

/// ローカル Webhook 受信口の設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WebhookSettings {
  /// 受信口を起動するか。
  pub enabled: bool,
  /// 待ち受けアドレス（ループバックのみ）。
  pub bind_addr: IpAddr,
  /// 待ち受けポート（`1024..=65535`、再読込不可）。
  pub port: u16,
  /// 共有シークレットを持つ環境変数名（有効時は必須）。
  pub secret_env: Option<EnvVarName>,
  /// 受け付ける本文の上限（`1024..=10485760` バイト）。
  pub max_body_bytes: u32,
  /// 転送元の識別子。
  pub orca_forward_source: String,
}

impl WebhookSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "webhook", KEYS);
    let enabled = section.boolean(ctx, "enabled", true);
    let bind_addr = read_ip_address(ctx, &section, "bind_addr", true);
    let port = section.integer(ctx, "port", IntSpec { min: 1024, max: 65_535, default: Some(18_765) });
    let secret_env = read_env_reference(ctx, &section, "secret_env", enabled.unwrap_or(true));
    let body_spec = IntSpec { min: 1024, max: 10_485_760, default: Some(1_048_576) };
    let max_body_bytes = section.integer(ctx, "max_body_bytes", body_spec);
    let source = section.text(ctx, "orca_forward_source", Some("orca-github-events"), false);
    Some(Self {
      enabled: enabled?,
      bind_addr: bind_addr?,
      port: u16::try_from(port?).ok()?,
      secret_env: secret_env?,
      max_body_bytes: u32::try_from(max_body_bytes?).ok()?,
      orca_forward_source: source?,
    })
  }
}
