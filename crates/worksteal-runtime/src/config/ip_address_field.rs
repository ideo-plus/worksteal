//! IP アドレス文字列フィールドの読み取り。

use std::net::IpAddr;

use super::ConfigErrorCode;
use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;

/// `key` を IPv4 / IPv6 アドレスとして読む。`loopback_only` なら非ループバックを `ForbiddenValue` で拒否する。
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
  if loopback_only && !addr.is_loopback() {
    ctx.reject(ConfigErrorCode::ForbiddenValue, section.path(key), format!("`{raw}` is not a loopback address"));
    return None;
  }
  Some(addr)
}
