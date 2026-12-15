//! 段 3e-1 の設定追補（N2 `orca.caller_handle`、N9 `CFG_SOCKET_PATH_TOO_LONG`）。

use worksteal_runtime::{ActiveConfig, ConfigErrorCode as Code, DaemonEffects, SocketPath};

use crate::fixtures::{ConfigDoc, FakeEnv, assert_rejects, load};

#[test]
fn caller_handle_is_optional_and_kept_when_given() {
  let absent = load(&ConfigDoc::valid(1).render()).expect("valid without caller_handle");
  assert_eq!(absent.orca().caller_handle, None);
  let given = load(&ConfigDoc::valid(1).top("orca.caller_handle", "orca_session_id:abc-1").render()).expect("valid");
  assert_eq!(given.orca().caller_handle.as_deref(), Some("orca_session_id:abc-1"));
  assert_ne!(absent.config_hash(), given.config_hash(), "the handle is part of config_hash");
}

#[test]
fn caller_handle_rejects_empty_spaces_and_option_like_values() {
  for raw in ["\"\"", "\"has space\"", "\"-flag\"", &format!("\"{}\"", "h".repeat(129))] {
    let yaml = ConfigDoc::valid(1).top("orca.caller_handle", raw).render();
    assert_rejects(&yaml, Code::InvalidFormat, "orca.caller_handle");
  }
  assert_rejects(
    &ConfigDoc::valid(1).top("orca.caller_handle", "7").render(),
    Code::TypeMismatch,
    "orca.caller_handle",
  );
}

#[test]
fn caller_handle_change_requires_restart() {
  let base = ConfigDoc::valid(1).top("orca.caller_handle", "first-handle").render();
  let next = ConfigDoc::valid(1).top("orca.caller_handle", "second-handle").render();
  let mut active = ActiveConfig::new(load(&base).expect("base"));
  let report = active.try_reload(next.as_bytes(), &FakeEnv::standard(), |_| 0).expect_err("restart required");
  assert!(report.violations().iter().any(|v| v.code() == Code::RestartRequired));
}

#[test]
fn socket_path_over_103_bytes_is_rejected_with_its_own_code() {
  let fits = format!("/{}", "w".repeat(SocketPath::MAX_BYTES - 2 - SocketPath::DRY_RUN_FILE_NAME.len()));
  let config = load(&ConfigDoc::valid(1).top("daemon.work_dir", &fits).render()).expect("103 bytes fits");
  assert_eq!(config.daemon().socket_path_for(DaemonEffects::DryRun).map(|p| p.as_path().as_os_str().len()), Some(103));
  assert_eq!(config.daemon().socket_path().map(|p| p.as_path().as_os_str().len()), Some(95));
  let too_long = format!("{fits}x");
  assert_rejects(
    &ConfigDoc::valid(1).top("daemon.work_dir", &too_long).render(),
    Code::SocketPathTooLong,
    "daemon.work_dir",
  );
  assert_eq!(Code::SocketPathTooLong.as_str(), "CFG_SOCKET_PATH_TOO_LONG");
}
