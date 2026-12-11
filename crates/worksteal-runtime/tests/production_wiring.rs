//! 本番のポートの組み立て（偽の `orca`・`gh`・`git` を置いた検索パス）と、受信口の bind（Webhook・`/metrics`）。

use std::ffi::OsString;
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc;

use tempfile::TempDir;
use worksteal_runtime::{
  EnvSnapshot, ProductionPorts, SecretValue, ShutdownPlan, SocketPath, StartupOutcome, StartupSequence, ValidatedConfig,
};

const SECRET_ENV: &str = "WS_TEST_WEBHOOK_SECRET";

fn free_port() -> u16 {
  TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr").port()
}

fn config(dir: &Path, extra: &str, second_agent: &str) -> ValidatedConfig {
  let yaml = format!(
    "schema_version: 1\ndaemon:\n  work_dir: {w}\nstorage:\n  sqlite_path: {db}\nwebhook:\n  secret_env: {SECRET_ENV}\n  port: {wp}\n\
     metrics:\n  port: {mp}\n{extra}orca:\n  caller_handle: orca_session_id:test\nrepositories:\n  - repo: acme/alpha\n    orca_repo_id: 00000000-0000-4000-8000-000000000000\n    local_clone_path: /srv/repos/r0\n    \
     lieutenant_bot: lieutenant\n    max_workers: 1\n    allowed_agents: [claude]\n    allowed_models: [claude-opus-5-5]\n  \
     - repo: acme/beta\n    orca_repo_id: 00000000-0000-4000-8000-000000000001\n    local_clone_path: /srv/repos/r1\n    \
     lieutenant_bot: lieutenant\n    max_workers: 1\n    allowed_agents: [{second_agent}]\n    allowed_models: [claude-opus-5-5]\n",
    w = dir.join("w").display(),
    db = dir.join("s").join("worksteal.db").display(),
    wp = free_port(),
    mp = free_port(),
  );
  let path = dir.join("worksteal.yaml");
  fs::write(&path, yaml).expect("config");
  StartupOutcome::validate_config(&path, &EnvSnapshot::from_names([SECRET_ENV])).expect("valid")
}

fn script(dir: &Path, name: &str, body: &str) {
  let path = dir.join(name);
  fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
  fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn bin_dir(run_id: &str) -> TempDir {
  let bin = tempfile::tempdir().expect("bin");
  let run = format!("printf '{{\"id\":\"r\",\"ok\":true,\"result\":{{\"runId\":{run_id}}}}}\\n'");
  script(bin.path(), "orca", &run);
  for name in ["gh", "git", "lsof", "sysctl", "heavy-queue"] {
    script(bin.path(), name, "exit 0");
  }
  bin
}

fn socket(dir: &Path) -> SocketPath {
  SocketPath::for_work_dir(&dir.join("w").display().to_string()).expect("socket")
}

#[test]
fn production_ports_assemble_with_the_current_orca_run() {
  let dir = tempfile::Builder::new().prefix("wsp").tempdir_in("/tmp").expect("tempdir");
  let config = config(dir.path(), "", "claude");
  let bin = bin_dir("\"run_1\"");
  let search = OsString::from(bin.path());
  let ports = ProductionPorts::assemble_with(&config, &socket(dir.path()), &search, Some("/nonexistent".into()));
  assert!(ports.is_ok(), "{:?}", ports.err());
}

#[test]
fn production_ports_refuse_a_missing_run_mixed_agents_and_missing_commands() {
  let dir = tempfile::Builder::new().prefix("wsp").tempdir_in("/tmp").expect("tempdir");
  let home = Some("/nonexistent".to_string());
  let no_run = bin_dir("null");
  let search = OsString::from(no_run.path());
  let shared = config(dir.path(), "", "claude");
  let refused = ProductionPorts::assemble_with(&shared, &socket(dir.path()), &search, home.clone());
  assert_eq!(refused.err(), Some("orca.caller_handle has no current run"));
  let mixed = config(dir.path(), "", "antigravity");
  let refused = ProductionPorts::assemble_with(&mixed, &socket(dir.path()), &search, home.clone());
  assert_eq!(refused.err(), Some("every repository must list the same first allowed_agents entry"));
  let empty = tempfile::tempdir().expect("empty");
  let refused = ProductionPorts::assemble_with(&shared, &socket(dir.path()), &OsString::from(empty.path()), home);
  assert_eq!(refused.err(), Some("a required command is not on PATH"));
}

#[test]
fn production_bind_starts_control_webhook_and_metrics_listeners() {
  let dir = tempfile::Builder::new().prefix("wsp").tempdir_in("/tmp").expect("tempdir");
  let config = config(dir.path(), "", "claude");
  let (inbox, _keep) = mpsc::sync_channel(8);
  let secret = SecretValue::from_string("test-only-secret".into());
  let listeners = StartupSequence::bind(&config, &socket(dir.path()), &inbox, false, secret).expect("bound");
  assert_eq!(listeners.len(), 3, "control, webhook and metrics");
  assert!(listeners.stop(&ShutdownPlan::within(std::time::Duration::from_secs(10))));
  let missing = StartupSequence::bind(&config, &socket(dir.path()), &inbox, false, None);
  assert_eq!(missing.err().map(|outcome| outcome.exit_code()), Some(3), "no secret, no webhook listener");
}

#[test]
fn a_non_loopback_metrics_address_stops_startup_with_exit_code_3() {
  let dir = tempfile::Builder::new().prefix("wsp").tempdir_in("/tmp").expect("tempdir");
  let config = config(dir.path(), "", "claude");
  let open = fs::read_to_string(dir.path().join("worksteal.yaml")).expect("yaml");
  let exposed = open.replace("metrics:\n", "metrics:\n  bind_addr: 0.0.0.0\n");
  fs::write(dir.path().join("worksteal.yaml"), exposed).expect("rewrite");
  let config_exposed =
    StartupOutcome::validate_config(&dir.path().join("worksteal.yaml"), &EnvSnapshot::from_names([SECRET_ENV]))
      .expect("non-loopback metrics is a valid configuration");
  drop(config);
  let (inbox, _keep) = mpsc::sync_channel(8);
  let secret = SecretValue::from_string("test-only-secret".into());
  let refused = StartupSequence::bind(&config_exposed, &socket(dir.path()), &inbox, false, secret);
  assert_eq!(refused.err().map(|outcome| outcome.exit_code()), Some(3));
}
