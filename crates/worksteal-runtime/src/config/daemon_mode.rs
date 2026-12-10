//! デーモンの常駐形態（`daemon.mode`）。

/// デーモンの常駐形態（`daemon.mode`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonMode {
  /// macOS `launchd` 配下で常駐する。
  Launchd,
  /// 端末の前面で実行する。
  Foreground,
}

impl DaemonMode {
  /// YAML 上の綴りと値の対応表。
  pub(crate) const CHOICES: &[(&str, Self)] = &[("launchd", Self::Launchd), ("foreground", Self::Foreground)];
}
