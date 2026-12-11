//! `launchd-plist`：設定から `daemon.work_dir` だけを読み、plist を `out` へ書く。

use std::io::Write;
use std::path::{Path, PathBuf};

use worksteal_runtime::{DaemonSettings, read_config_bounded};

use super::CliExit;
use super::render_launchd_plist::{DEFAULT_PATH, render_launchd_plist};

/// 設定を読めない・`work_dir` がない・絶対パスでないときは 2。パスが UTF-8 でなければ 64。
pub(crate) fn run_launchd_plist(
  config: &Path,
  binary: &Path,
  path: Option<String>,
  out: &mut dyn Write,
  err: &mut dyn Write,
) -> CliExit {
  let (Some(config_text), Some(binary_text)) = (config.to_str(), binary.to_str()) else {
    let _ = writeln!(err, "worksteal: --config and --binary must be UTF-8 paths");
    return CliExit::Usage;
  };
  let work_dir = read_config_bounded(config)
    .ok()
    .and_then(|bytes| DaemonSettings::work_dir_from_yaml(&bytes))
    .filter(|dir| PathBuf::from(dir).is_absolute());
  let Some(work_dir) = work_dir else {
    let _ = writeln!(err, "worksteal: daemon.work_dir must be an absolute path in --config");
    return CliExit::ConfigError;
  };
  let path = path.unwrap_or_else(|| DEFAULT_PATH.to_string());
  let _ = out.write_all(render_launchd_plist(binary_text, config_text, &work_dir, &path).as_bytes());
  CliExit::Success
}
