//! `metrics` 節の検証済み設定。

use std::net::IpAddr;

use super::ConfigErrorCode;
use super::ip_address_field::read_ip_address;
use super::mapping_reader::{IntSpec, MappingReader};
use super::validation_context::ValidationContext;

const KEYS: &[&str] = &["enabled", "bind_addr", "port", "path"];

/// Prometheus メトリクス公開口の設定。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MetricsSettings {
  /// 公開口を起動するか。
  pub enabled: bool,
  /// 待ち受けアドレス（有効な任意の IP。非ループバックは起動ログで警告する）。
  pub bind_addr: IpAddr,
  /// 待ち受けポート（`1024..=65535`、再読込不可）。
  pub port: u16,
  /// 公開パス（`/` で始まる空白なし ASCII）。
  pub path: String,
}

impl MetricsSettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, root: &MappingReader<'_>) -> Option<Self> {
    let section = root.section(ctx, "metrics", KEYS);
    let enabled = section.boolean(ctx, "enabled", true);
    let bind_addr = read_ip_address(ctx, &section, "bind_addr", false);
    let port = section.integer(ctx, "port", IntSpec { min: 1024, max: 65_535, default: Some(19_108) });
    let path = section.text(ctx, "path", Some("/metrics"), false).filter(|path| {
      let valid = path.starts_with('/') && path.bytes().all(|b| b.is_ascii_graphic());
      if !valid {
        ctx.reject(
          ConfigErrorCode::InvalidFormat,
          section.path("path"),
          "path must start with `/` and be ASCII without spaces",
        );
      }
      valid
    });
    Some(Self { enabled: enabled?, bind_addr: bind_addr?, port: u16::try_from(port?).ok()?, path: path? })
  }
}
