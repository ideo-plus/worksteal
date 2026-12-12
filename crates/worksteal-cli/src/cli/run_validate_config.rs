//! `validate-config`：設定を検証し、全違反を出す（DB・ソケット・外部コマンドに触れない）。

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use worksteal_runtime::{ConfigViolation, StartupSequence, ValidatedConfig, read_config_bounded};

use super::json_text::quote;
use super::{CliContext, CliExit};

/// 違反がなければ 0（`config_hash` を出す）、あれば全違反を出して 2。`flags` は `(json, production)`。
/// 違反の文面は検証器の固定の文面とキーの位置だけで、設定の値や環境変数の値は入らない。
pub(crate) fn run_validate_config(
  path: &Path,
  (json, production): (bool, bool),
  context: &CliContext<'_>,
  (out, err): (&mut dyn Write, &mut dyn Write),
) -> CliExit {
  match validate(path, context, production) {
    | Ok(config) => {
      let hash = config.config_hash().to_hex();
      let written = if json {
        writeln!(out, "{{\"valid\":true,\"config_hash\":{}}}", quote(&hash))
      } else {
        writeln!(out, "valid config_hash={hash}")
      };
      CliExit::Success.after_write(written)
    },
    | Err(violations) => {
      let written =
        if json { writeln!(out, "{}", violations_json(&violations)) } else { write_lines(err, &violations) };
      CliExit::ConfigError.after_write(written)
    },
  }
}

/// 有界読込・検証・（`production` なら）本番の前提の検査。
pub(crate) fn validate(
  path: &Path,
  context: &CliContext<'_>,
  production: bool,
) -> Result<ValidatedConfig, Vec<ConfigViolation>> {
  let bytes = read_config_bounded(path).map_err(|violation| vec![violation])?;
  let config = ValidatedConfig::from_yaml(&bytes, context.env).map_err(|report| report.violations().to_vec())?;
  let violations = if production { StartupSequence::production_violations(&config) } else { Vec::new() };
  if violations.is_empty() { Ok(config) } else { Err(violations) }
}

fn write_lines(err: &mut dyn Write, violations: &[ConfigViolation]) -> std::io::Result<()> {
  for violation in violations {
    writeln!(err, "{} {}: {}", violation.code(), violation.path(), violation.message())?;
  }
  Ok(())
}

fn violations_json(violations: &[ConfigViolation]) -> String {
  let mut out = String::from("{\"valid\":false,\"violations\":[");
  for (i, violation) in violations.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    let _ = write!(
      out,
      "{{\"code\":{},\"path\":{},\"message\":{}}}",
      quote(violation.code().as_str()),
      quote(&violation.path().to_string()),
      quote(violation.message())
    );
  }
  out.push_str("]}");
  out
}
