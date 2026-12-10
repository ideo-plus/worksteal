//! 秘密情報を参照する環境変数名フィールドの読み取り（形式と設定有無の検査）。

use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;
use super::{ConfigErrorCode, EnvVarName};

/// `key` の環境変数名を読む。`required` なら欠落を拒否し、指定があれば設定済みかを `EnvLookup` で確かめる。
/// 外側の `None` は違反、内側の `None` は省略を表す。
pub(crate) fn read_env_reference(
  ctx: &mut ValidationContext<'_>,
  section: &MappingReader<'_>,
  key: &str,
  required: bool,
) -> Option<Option<EnvVarName>> {
  let path = section.path(key);
  let Some(raw) = section.optional_text(ctx, key, false)? else {
    if required {
      ctx.reject(
        ConfigErrorCode::MissingField,
        path,
        format!("`{key}` is required and must name an environment variable"),
      );
      return None;
    }
    return Some(None);
  };
  let Some(name) = EnvVarName::parse(&raw) else {
    let message = "must be an environment variable name matching [A-Z_][A-Z0-9_]* (never the secret itself)";
    ctx.reject(ConfigErrorCode::InvalidFormat, path, message);
    return None;
  };
  if required && !ctx.env().is_set(&name) {
    ctx.reject(ConfigErrorCode::EnvVarUnset, path, format!("environment variable `{name}` is not set"));
    return None;
  }
  Some(Some(name))
}
