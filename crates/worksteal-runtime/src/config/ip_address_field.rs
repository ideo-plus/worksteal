//! IP アドレス文字列フィールドの読み取り。

use std::net::IpAddr;

use super::ConfigErrorCode;
use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;

/// `key` を IPv4 / IPv6 アドレスとして読み、正規形（`IpAddr` の表示形式）で記録する。
/// `loopback_only` なら `127.0.0.0/8` と `::1` 以外（IPv4 射影アドレスを含む）を `ForbiddenValue` で拒否する。
pub(crate) fn read_ip_address(
  ctx: &mut ValidationContext<'_>,
  section: &MappingReader<'_>,
  key: &str,
  loopback_only: bool,
) -> Option<IpAddr> {
  let raw = section.text(ctx, key, Some("127.0.0.1"), false)?;
  let Ok(addr) = raw.parse::<IpAddr>() else {
    ctx.reject(ConfigErrorCode::InvalidFormat, section.path(key), format!("`{raw}` is not a valid IP address"));
    return None;
  };
  ctx.normalize(&section.path(key), format!("{:?}", addr.to_string()));
  if loopback_only && !addr.is_loopback() {
    ctx.reject(ConfigErrorCode::ForbiddenValue, section.path(key), format!("`{raw}` is not a loopback address"));
    return None;
  }
  Some(addr)
}
