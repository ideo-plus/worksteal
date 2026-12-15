//! 制御ソケットの場所の決め方：`--socket` → `WORKSTEAL_SOCKET` → `--config`（`daemon.work_dir` と `daemon.effects`
//! だけを読み、その段階のデーモンのソケットを引く。`status` の `--observe`・`--dry-run` は段階を上書きする）。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use worksteal_runtime::{DaemonEffects, DaemonSettings, SocketPath, read_config_bounded};

use super::CliExit;

/// `--socket`・`--config` の指定。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ControlTarget {
  /// `--socket <path>`。
  pub socket: Option<PathBuf>,
  /// `--config <path>`。
  pub config: Option<PathBuf>,
  /// `--config` から引くソケットの段階の上書き（`status --observe`・`--dry-run`）。
  pub effects: Option<DaemonEffects>,
}

impl ControlTarget {
  /// ソケットを決める。どれも無い・長すぎるソケットは 64、設定から `daemon.work_dir`・`daemon.effects` を
  /// 取り出せなければ 2。
  /// 設定の全体は検証しない（環境変数の有無に左右されない）。
  pub fn resolve(&self, socket_env: Option<&OsStr>) -> Result<SocketPath, CliExit> {
    if let Some(socket) = &self.socket {
      return SocketPath::explicit(socket).map_err(|_| CliExit::Usage);
    }
    if let Some(socket) = socket_env.filter(|value| !value.is_empty()) {
      return SocketPath::explicit(Path::new(socket)).map_err(|_| CliExit::Usage);
    }
    let Some(config) = &self.config else { return Err(CliExit::Usage) };
    let bytes = read_config_bounded(config).map_err(|_| CliExit::ConfigError)?;
    let socket = match self.effects {
      | Some(effects) => {
        DaemonSettings::work_dir_from_yaml(&bytes).and_then(|work_dir| SocketPath::for_effects(&work_dir, effects).ok())
      },
      | None => DaemonSettings::control_socket_from_yaml(&bytes),
    };
    socket.ok_or(CliExit::ConfigError)
  }
}

#[cfg(test)]
mod tests {
  use std::ffi::OsStr;
  use std::path::PathBuf;

  use super::ControlTarget;
  use crate::CliExit;
  use worksteal_runtime::DaemonEffects;

  #[test]
  fn the_explicit_socket_wins_then_the_environment_then_the_config() {
    let dir = std::env::temp_dir().join(format!("wscli-target-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tempdir");
    let config = dir.join("c.yaml");
    std::fs::write(&config, "daemon:\n  work_dir: /var/ws\n").expect("write");
    let both = ControlTarget { socket: Some(PathBuf::from("/a.sock")), config: Some(config.clone()), effects: None };
    let path = |t: &ControlTarget, env: Option<&str>| t.resolve(env.map(OsStr::new)).map(|s| s.as_path().to_path_buf());
    assert_eq!(path(&both, Some("/b.sock")), Ok(PathBuf::from("/a.sock")));
    let from_config = ControlTarget { socket: None, config: Some(config.clone()), effects: None };
    assert_eq!(path(&from_config, Some("/b.sock")), Ok(PathBuf::from("/b.sock")));
    assert_eq!(path(&from_config, Some("")), Ok(PathBuf::from("/var/ws/worksteal.sock")));
    assert_eq!(path(&from_config, None), Ok(PathBuf::from("/var/ws/worksteal.sock")));
    assert_eq!(path(&ControlTarget::default(), None), Err(CliExit::Usage));
    let missing = ControlTarget { socket: None, config: Some(dir.join("none.yaml")), effects: None };
    assert_eq!(path(&missing, None), Err(CliExit::ConfigError));
    let long =
      ControlTarget { socket: Some(PathBuf::from(format!("/{}", "s".repeat(120)))), config: None, effects: None };
    assert_eq!(path(&long, None), Err(CliExit::Usage));
    let dry = dir.join("dry.yaml");
    std::fs::write(&dry, "daemon:\n  work_dir: /var/ws\n  effects: dry_run\n").expect("write");
    let from_dry = ControlTarget { socket: None, config: Some(dry), effects: None };
    assert_eq!(path(&from_dry, None), Ok(PathBuf::from("/var/ws/worksteal.dry-run.sock")));
    let flagged = ControlTarget { socket: None, config: Some(config), effects: Some(DaemonEffects::Observe) };
    assert_eq!(path(&flagged, None), Ok(PathBuf::from("/var/ws/worksteal.observe.sock")));
    std::fs::remove_dir_all(&dir).expect("cleanup");
  }
}
