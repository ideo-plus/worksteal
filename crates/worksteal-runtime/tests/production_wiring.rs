//! 本番のポートの組み立て（偽の `orca`・`gh`・`git` を置いた検索パス）と、受信口の bind（Webhook・`/metrics`）。

use std::ffi::OsString;
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use tempfile::TempDir;
use worksteal_domain::FencingEpoch;
use worksteal_runtime::{
  ChildWorktreePlan, ConfigErrorCode, DaemonEffects, DaemonPorts, DaemonProcess, EnvSnapshot, IdempotencyKey,
  LieutenantMessage, LieutenantNotice, PortErrorKind, ProductionPorts, RepoId, SecretValue, ShutdownPlan, SocketPath,
  StartupOutcome, StartupSequence, TaskUlid, ValidatedConfig, WorktreeBase,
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
  let listeners =
    StartupSequence::bind(&config, &socket(dir.path()), &inbox, DaemonEffects::Production, secret).expect("bound");
  assert_eq!(listeners.len(), 3, "control, webhook and metrics");
  assert!(listeners.stop(&ShutdownPlan::within(std::time::Duration::from_secs(10))));
  let missing = StartupSequence::bind(&config, &socket(dir.path()), &inbox, DaemonEffects::Production, None);
  assert_eq!(missing.err().map(|outcome| outcome.exit_code()), Some(3), "no secret, no webhook listener");
  assert!(!socket(dir.path()).as_path().exists(), "REV46-008: the control socket bound before the failure is removed");
  let again = StartupSequence::bind(
    &config,
    &socket(dir.path()),
    &inbox,
    DaemonEffects::Production,
    SecretValue::from_string("s".into()),
  );
  assert!(again.expect("the control socket can be bound again").stop(&ShutdownPlan::within(Duration::from_secs(10))));
}

#[test]
fn a_non_loopback_metrics_address_is_still_refused_by_the_listener_with_exit_code_3() {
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
  let refused = StartupSequence::bind(&config_exposed, &socket(dir.path()), &inbox, DaemonEffects::Production, secret);
  assert_eq!(refused.err().map(|outcome| outcome.exit_code()), Some(3));
}

fn write_config(dir: &Path, body: &str) -> std::path::PathBuf {
  let path = dir.join("worksteal.yaml");
  fs::write(&path, body).expect("config");
  path
}

/// `extra` は `orca:` の直前に入れるトップレベルの節、`repos` は `repositories:` の要素。
fn production_yaml(dir: &Path, extra: &str, orca: &str, repos: &str) -> String {
  format!(
    "schema_version: 1\ndaemon:\n  work_dir: {w}\nstorage:\n  sqlite_path: {db}\nwebhook:\n  enabled: false\n\
     metrics:\n  port: {mp}\n{extra}orca:\n  caller_handle: orca_session_id:test\n{orca}repositories:\n{repos}",
    w = dir.join("w").display(),
    db = dir.join("s").join("worksteal.db").display(),
    mp = free_port(),
  )
}

fn repo_yaml(name: &str, n: u8, clone: &str, agent: &str, tail: &str) -> String {
  format!(
    "  - repo: {name}\n    orca_repo_id: 00000000-0000-4000-8000-00000000000{n}\n    local_clone_path: {clone}\n    \
     lieutenant_bot: lieutenant\n    max_workers: 1\n    allowed_agents: [{agent}]\n    allowed_models: [claude-opus-5-5]\n{tail}"
  )
}

/// REV46-007：設定だけで判定できる本番の前提の違反は、DB・ソケット・Orca に触れる前に終了コード 2 で止める。
#[test]
fn production_preconditions_from_the_configuration_stop_startup_with_exit_code_2() {
  let cases = [
    ("metrics.bind_addr", "metrics:\n  bind_addr: 0.0.0.0\n", "", repo_yaml("acme/alpha", 0, "/srv/r0", "claude", "")),
    (
      "orca.start_gate_command",
      "",
      "  start_gate_command: bin/gate\n",
      repo_yaml("acme/alpha", 0, "/srv/r0", "claude", ""),
    ),
    ("repositories[0].local_clone_path", "", "", repo_yaml("acme/alpha", 0, "srv/r0", "claude", "")),
    (
      "repositories[1].allowed_agents",
      "",
      "",
      repo_yaml("acme/alpha", 0, "/srv/r0", "claude", "") + &repo_yaml("acme/beta", 1, "/srv/r1", "antigravity", ""),
    ),
  ];
  for (field, extra, orca, repos) in cases {
    let dir = tempfile::Builder::new().prefix("wsv").tempdir_in("/tmp").expect("tempdir");
    let yaml = production_yaml(dir.path(), "", orca, &repos)
      .replace("metrics:\n", if extra.is_empty() { "metrics:\n" } else { extra });
    let path = write_config(dir.path(), &yaml);
    let config = StartupOutcome::validate_config(&path, &EnvSnapshot::default()).expect("a valid configuration");
    let violations = StartupSequence::production_violations(&config);
    assert!(violations.iter().any(|v| v.path().to_string() == field), "{field}: {violations:?}");
    assert_eq!(
      StartupSequence::admit(config.clone(), DaemonEffects::Production).err().map(|o| o.exit_code()),
      Some(2),
      "{field}"
    );
    assert!(
      StartupSequence::admit(config.clone(), DaemonEffects::DryRun).is_ok(),
      "{field}: dry-run does not need production ports"
    );
    let listener = matches!(field, "metrics.bind_addr" | "daemon.work_dir");
    assert_eq!(
      StartupSequence::admit(config, DaemonEffects::Observe).is_err(),
      listener,
      "{field}: observe mode checks the listener prerequisites only"
    );
    assert_eq!(DaemonProcess::new(&path, DaemonEffects::Production).run(), 2, "{field}");
    assert!(!dir.path().join("s").exists() && !dir.path().join("w").exists(), "{field}: no database, no work_dir");
  }
  let relative = tempfile::Builder::new().prefix("wsv").tempdir_in("/tmp").expect("tempdir");
  let yaml = production_yaml(relative.path(), "", "", &repo_yaml("acme/alpha", 0, "/srv/r0", "claude", ""))
    .replace(&format!("work_dir: {}", relative.path().join("w").display()), "work_dir: relative/w");
  let config = StartupOutcome::validate_config(&write_config(relative.path(), &yaml), &EnvSnapshot::default())
    .expect("a relative work_dir is a valid configuration");
  let violations = StartupSequence::production_violations(&config);
  assert!(violations.iter().any(|v| v.path().to_string() == "daemon.work_dir"), "{violations:?}");
  assert!(violations.iter().all(|v| v.code() != ConfigErrorCode::MissingField));
}

const FAKE_ORCA: &str = "printf '%s\\n' \"$*\" >> \"${0%/*}/orca.log\"\n\
  printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"runId\":\"run_1\"}}\\n'";

/// どの呼び出しにも、ラベル `urgent` の Issue 1 件と PR 0 件を返す偽の `gh`。
const FAKE_GH: &str = r#"printf '%s\n' '{"data":{"rateLimit":{"cost":1,"remaining":4000,"resetAt":"2026-12-11T23:51:53Z"},"repository":{"id":"R_x","issues":{"totalCount":1,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[{"number":1,"state":"OPEN","updatedAt":"2026-12-01T00:00:00Z","labels":{"totalCount":1,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[{"name":"urgent"}]},"parent":null,"blockedBy":{"totalCount":0,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[]}}]},"pullRequests":{"totalCount":0,"pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[]}}}}'"#;

fn notice_for(repo: &str) -> LieutenantMessage {
  LieutenantMessage {
    channel: None,
    idempotency_key: IdempotencyKey::parse("notify:acme/alpha:01ARZ3NDEKTSV4RRFFQ69G5FAV:abandoned:2").expect("key"),
    repo: RepoId::parse(repo).expect("repo"),
    target_bot: "lieutenant".to_string(),
    body: LieutenantNotice::DeliveryAbandoned {
      abandoned_key: IdempotencyKey::parse("orca:acme/alpha:01ARZ3NDEKTSV4RRFFQ69G5FAV:spawn:2").expect("key"),
      task: None,
      detail: "test-only".to_string(),
    },
  }
}

fn child_plan(repo: &str) -> ChildWorktreePlan {
  ChildWorktreePlan {
    repo: RepoId::parse(repo).expect("repo"),
    base: WorktreeBase::DefaultBranch,
    task: TaskUlid::parse("01ARZ3NDEKTSV4RRFFQ69G5FAV").expect("task"),
    epoch: FencingEpoch::new(2).expect("epoch"),
  }
}

/// REV46-002：再読込で本番のポートを新しい設定から組み直す。追加したリポジトリへポーリング・起動ができ、
/// ラベル方針・連絡の経路・`child_worktree_prefix` の変更が効く。`run-current` は呼び直さない。
#[test]
fn a_hot_reload_rebuilds_the_production_ports_from_the_new_configuration() {
  let dir = tempfile::Builder::new().prefix("wsr").tempdir_in("/tmp").expect("tempdir");
  let bin = tempfile::tempdir().expect("bin");
  script(bin.path(), "orca", FAKE_ORCA);
  script(bin.path(), "gh", FAKE_GH);
  for name in ["git", "lsof", "sysctl", "heavy-queue"] {
    script(bin.path(), name, "exit 0");
  }
  let search = OsString::from(bin.path());
  let alpha_before = "    escalation:\n      channel: stdout\n    worktree:\n      child_worktree_prefix: old\n";
  let alpha_after = "    escalation:\n      channel: orca-mail\n    worktree:\n      child_worktree_prefix: new\n    \
                     priority:\n      bug_first_labels: [urgent]\n";
  let before = production_yaml(dir.path(), "", "", &repo_yaml("acme/alpha", 0, "/srv/r0", "claude", alpha_before));
  let path = write_config(dir.path(), &before);
  let config = StartupOutcome::validate_config(&path, &EnvSnapshot::default()).expect("valid");
  let socket = socket(dir.path());
  let mut ports =
    ProductionPorts::assemble_with(&config, &socket, &search, Some("/nonexistent".into())).expect("ports");
  let gamma = RepoId::parse("acme/gamma").expect("repo");
  let alpha = RepoId::parse("acme/alpha").expect("repo");
  let unknown = ports.bundle().github.fetch_repo_snapshot(&gamma).err().map(|e| e.detail().to_string());
  assert_eq!(unknown.as_deref(), Some("label_policy_missing"));
  let snapshot = ports.bundle().github.fetch_repo_snapshot(&alpha).expect("snapshot");
  assert!(!snapshot.issues[0].is_bug, "`urgent` is not a bug label before the reload");
  let path_before = ports.bundle().git.prepare_child_worktree(&child_plan("acme/alpha")).expect("child");
  assert!(path_before.as_path().display().to_string().contains("/old"), "{}", path_before.as_path().display());
  assert!(ports.bundle().git.prepare_child_worktree(&child_plan("acme/gamma")).is_err(), "no layout before the reload");
  let run_current_calls = fs::read_to_string(bin.path().join("orca.log")).expect("log").lines().count();

  let after = production_yaml(
    dir.path(),
    "",
    "",
    &(repo_yaml("acme/alpha", 0, "/srv/r0", "claude", alpha_after)
      + &repo_yaml("acme/gamma", 2, "/srv/r2", "claude", "")),
  );
  let path = write_config(dir.path(), &after);
  let next = StartupOutcome::validate_config(&path, &EnvSnapshot::default()).expect("valid");
  let mut ports = ports.rebuild(&next).expect("rebuilt").expect("production ports are rebuilt");
  assert!(ports.bundle().github.fetch_repo_snapshot(&gamma).is_ok(), "the added repository is polled");
  let snapshot = ports.bundle().github.fetch_repo_snapshot(&alpha).expect("snapshot");
  assert!(snapshot.issues[0].is_bug, "the reloaded label policy is used");
  let path_after = ports.bundle().git.prepare_child_worktree(&child_plan("acme/alpha")).expect("child");
  assert!(path_after.as_path().display().to_string().contains("/new"), "{}", path_after.as_path().display());
  assert!(
    ports.bundle().git.prepare_child_worktree(&child_plan("acme/gamma")).is_ok(),
    "the added repository launches"
  );
  let _ = ports.bundle().notifier.deliver(&notice_for("acme/alpha"));
  let log = fs::read_to_string(bin.path().join("orca.log")).expect("log");
  assert!(log.lines().skip(run_current_calls).any(|line| line.contains("--type=escalation")), "{log}");
  assert!(
    log.lines().skip(run_current_calls).all(|line| !line.contains("run-current")),
    "run-current is not called again"
  );
}

/// REV46-002：本番の前提を満たさない再読込は、組み直しの段で拒否する（呼び出し側は旧ポートを使い続ける）。
#[test]
fn a_reload_that_breaks_production_preconditions_is_refused_before_the_ports_change() {
  let dir = tempfile::Builder::new().prefix("wsr").tempdir_in("/tmp").expect("tempdir");
  let bin = bin_dir("\"run_1\"");
  let search = OsString::from(bin.path());
  let before = production_yaml(dir.path(), "", "", &repo_yaml("acme/alpha", 0, "/srv/r0", "claude", ""));
  let config =
    StartupOutcome::validate_config(&write_config(dir.path(), &before), &EnvSnapshot::default()).expect("valid");
  let ports = ProductionPorts::assemble_with(&config, &socket(dir.path()), &search, None).expect("ports");
  let mixed = production_yaml(
    dir.path(),
    "",
    "",
    &(repo_yaml("acme/alpha", 0, "/srv/r0", "claude", "") + &repo_yaml("acme/beta", 1, "/srv/r1", "antigravity", "")),
  );
  let next =
    StartupOutcome::validate_config(&write_config(dir.path(), &mixed), &EnvSnapshot::default()).expect("valid");
  let refused = ports.rebuild(&next).expect_err("refused");
  assert_eq!(refused.path().to_string(), "repositories[1].allowed_agents");
}

/// `limited` という印のファイルがある間はレート制限で失敗し、呼ばれるたびに `gh.log` へ 1 行残す偽の `gh`。
fn limited_gh() -> String {
  format!(
    "printf 'call\\n' >> \"${{0%/*}}/gh.log\"\nif [ -e \"${{0%/*}}/limited\" ]; then echo 'API rate limit exceeded' >&2; exit 1; fi\n{FAKE_GH}"
  )
}

/// RR46-004：レート制限の冷却中に再読込でポートを組み直しても、冷却期限は引き継がれ `gh` を呼び始めない。
#[test]
fn a_reload_keeps_the_github_rate_limit_cooldown() {
  let dir = tempfile::Builder::new().prefix("wsl").tempdir_in("/tmp").expect("tempdir");
  let bin = bin_dir("\"run_1\"");
  script(bin.path(), "gh", &limited_gh());
  let search = OsString::from(bin.path());
  let yaml = production_yaml(dir.path(), "", "", &repo_yaml("acme/alpha", 0, "/srv/r0", "claude", ""));
  let config =
    StartupOutcome::validate_config(&write_config(dir.path(), &yaml), &EnvSnapshot::default()).expect("valid");
  let mut ports = ProductionPorts::assemble_with(&config, &socket(dir.path()), &search, None).expect("ports");
  let alpha = RepoId::parse("acme/alpha").expect("repo");
  fs::write(bin.path().join("limited"), "").expect("limit");
  let limited = ports.bundle().github.fetch_repo_snapshot(&alpha).err().map(|e| e.kind());
  assert_eq!(limited, Some(PortErrorKind::RateLimited));
  fs::remove_file(bin.path().join("limited")).expect("unlimit");
  let calls = fs::read_to_string(bin.path().join("gh.log")).expect("log").lines().count();
  let mut ports = ports.rebuild(&config).expect("rebuilt").expect("production ports are rebuilt");
  let paused = ports.bundle().github.fetch_repo_snapshot(&alpha).err().map(|e| e.detail().to_string());
  assert_eq!(paused.as_deref(), Some("rate_limit_paused"), "the cooldown survives the reload");
  let after = fs::read_to_string(bin.path().join("gh.log")).expect("log").lines().count();
  assert_eq!(after, calls, "gh is not called while cooling down");
}

/// `repo list` には 3 つのリポジトリの表示名を、それ以外には今の Run を返し、引数を `orca.log` へ残す偽の `orca`。
const LISTING_ORCA: &str = "printf '%s\\n' \"$*\" >> \"${0%/*}/orca.log\"\n\
  case \"$*\" in *'repo list'*) printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"repos\":[\
{\"id\":\"00000000-0000-4000-8000-000000000000\",\"displayName\":\"alpha\"},\
{\"id\":\"00000000-0000-4000-8000-000000000002\",\"displayName\":\"gamma\"}]}}\\n' ;; \
  *) printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"runId\":\"run_1\"}}\\n' ;; esac";

fn repo_list_calls(bin: &Path) -> usize {
  fs::read_to_string(bin.join("orca.log")).expect("log").lines().filter(|line| line.contains("repo list")).count()
}

/// RR46-009：起動前ゲートの表示名は再読込で引き継ぎ、既存のリポジトリだけの変更では `orca repo list` を呼ばない。
/// リポジトリを足したときだけ引き直す。
#[test]
fn a_reload_reuses_the_gate_display_names_unless_a_repository_is_added() {
  let dir = tempfile::Builder::new().prefix("wsg").tempdir_in("/tmp").expect("tempdir");
  let bin = bin_dir("\"run_1\"");
  script(bin.path(), "orca", LISTING_ORCA);
  let search = OsString::from(bin.path());
  let gate = "  start_gate_command: /usr/bin/true\n";
  let alpha = |tail: &str| repo_yaml("acme/alpha", 0, "/srv/r0", "claude", tail);
  let load = |yaml: String| {
    StartupOutcome::validate_config(&write_config(dir.path(), &yaml), &EnvSnapshot::default()).expect("valid")
  };
  let config = load(production_yaml(dir.path(), "", gate, &alpha("")));
  let ports = ProductionPorts::assemble_with(&config, &socket(dir.path()), &search, None).expect("ports");
  assert_eq!(repo_list_calls(bin.path()), 1, "the display names are listed at startup");
  let changed = load(production_yaml(dir.path(), "", gate, &alpha("").replace("max_workers: 1", "max_workers: 2")));
  let ports = ports.rebuild(&changed).expect("rebuilt").expect("production ports are rebuilt");
  assert_eq!(repo_list_calls(bin.path()), 1, "an existing repository's change reuses the names");
  let added =
    load(production_yaml(dir.path(), "", gate, &(alpha("") + &repo_yaml("acme/gamma", 2, "/srv/r2", "claude", ""))));
  let _ports = ports.rebuild(&added).expect("rebuilt").expect("production ports are rebuilt");
  assert_eq!(repo_list_calls(bin.path()), 2, "an added repository lists the names again");
}

/// `orca.log` に引数を残し、`repo list` には alpha の表示名を、同じ場所に `beta` があれば beta の表示名も返す偽の `orca`。
const LATE_LISTING_ORCA: &str = "printf '%s\\n' \"$*\" >> \"${0%/*}/orca.log\"\n\
  beta=''; if [ -e \"${0%/*}/beta\" ]; then beta=',{\"id\":\"00000000-0000-4000-8000-000000000001\",\"displayName\":\"beta\"}'; fi\n\
  case \"$*\" in *'repo list'*) printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"repos\":[\
{\"id\":\"00000000-0000-4000-8000-000000000000\",\"displayName\":\"alpha\"}%s]}}\\n' \"$beta\" ;; \
  *) printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"runId\":\"run_1\"}}\\n' ;; esac";

/// PRRT_kwDOWNkIuc7C_yj_：`orca repo list` が解決しなかった `orca_repo_id` は引き継ぎの集合に入れない。同じ設定の
/// 再読込で引き直し、Orca に現れたら解決してから引き継ぐ。
#[test]
fn an_unresolved_orca_repo_id_is_listed_again_on_reload() {
  let dir = tempfile::Builder::new().prefix("wsu").tempdir_in("/tmp").expect("tempdir");
  let bin = bin_dir("\"run_1\"");
  script(bin.path(), "orca", LATE_LISTING_ORCA);
  let search = OsString::from(bin.path());
  let gate = "  start_gate_command: /usr/bin/true\n";
  let repos = repo_yaml("acme/alpha", 0, "/srv/r0", "claude", "") + &repo_yaml("acme/beta", 1, "/srv/r1", "claude", "");
  let yaml = production_yaml(dir.path(), "", gate, &repos);
  let config =
    StartupOutcome::validate_config(&write_config(dir.path(), &yaml), &EnvSnapshot::default()).expect("valid");
  let ports = ProductionPorts::assemble_with(&config, &socket(dir.path()), &search, None).expect("ports");
  assert_eq!(repo_list_calls(bin.path()), 1, "the display names are listed at startup");
  let ports = ports.rebuild(&config).expect("rebuilt").expect("production ports are rebuilt");
  assert_eq!(repo_list_calls(bin.path()), 2, "beta was not resolved, so the reload lists again");
  fs::write(bin.path().join("beta"), "").expect("beta appears in orca");
  let ports = ports.rebuild(&config).expect("rebuilt").expect("production ports are rebuilt");
  assert_eq!(repo_list_calls(bin.path()), 3, "the reload resolves beta");
  let _ports = ports.rebuild(&config).expect("rebuilt").expect("production ports are rebuilt");
  assert_eq!(repo_list_calls(bin.path()), 3, "every id is resolved, so the names are reused");
}

/// RR46-005：起動時の設定違反は、違反ごとに `code` と `path` を持つ `startup_failed` の JSON 1 行になる。
/// 設定の生の値（相対パスに埋めた番兵）は出さない。
#[test]
fn every_startup_violation_is_logged_with_its_code_and_path() {
  let dir = tempfile::Builder::new().prefix("wsv").tempdir_in("/tmp").expect("tempdir");
  let sentinel = "sentinel-raw-value-5d1e";
  let repos = repo_yaml("acme/alpha", 0, &format!("srv/{sentinel}"), "claude", "");
  let yaml = production_yaml(dir.path(), "", &format!("  start_gate_command: bin/{sentinel}\n"), &repos);
  let config =
    StartupOutcome::validate_config(&write_config(dir.path(), &yaml), &EnvSnapshot::default()).expect("valid");
  let outcome = StartupSequence::admit(config, DaemonEffects::Production).expect_err("refused");
  let lines: Vec<serde_json::Value> = outcome
    .log_records(1)
    .iter()
    .map(|record| {
      let line = record.to_json_line();
      assert!(!line.contains(sentinel), "no raw configuration value: {line}");
      serde_json::from_str(&line).expect("json")
    })
    .collect();
  let fields: Vec<(&str, &str, &str)> = lines
    .iter()
    .map(|line| {
      (line["event"].as_str().unwrap_or(""), line["code"].as_str().unwrap_or(""), line["path"].as_str().unwrap_or(""))
    })
    .collect();
  assert!(fields.len() >= 2, "{fields:?}");
  assert!(fields.iter().all(|(event, code, _)| *event == "startup_failed" && code.starts_with("CFG_")), "{fields:?}");
  for path in ["orca.start_gate_command", "repositories[0].local_clone_path"] {
    assert!(fields.iter().any(|(_, _, logged)| *logged == path), "{path}: {fields:?}");
  }
}

/// PRRT_kwDOWNkIuc7DZZr-：ゲート記録待ちの起動行を残したまま設定からリポジトリを削除しても、
/// 再読込・再起動の両方で元の表示名による `record-start` を完了し、他プールのゲート対象起動を再開できる。
#[test]
fn removed_repo_retains_gate_display_name_for_pending_record_start_across_reload_and_restart() {
  use worksteal_domain::{
    GlobalHostBudget, IssueNumber, ObservedGitHubState, Permille, PrNumber, PriorityTier, TimestampSecs,
  };
  use worksteal_runtime::{
    ConfigInput, ControlInput, FakeClock, FakeGitHub, FakeHostBudget, FakeNotifier, GitWorktreePort, HostBudgetSample,
    ObservationInput, PortBundle, PortError, PullRequestSnapshot, RepoSnapshot, RetrySchedule, RuntimeCore,
    RuntimeInput, SqliteStore, SyncDriver, TaskControl, TimerInput, WorktreeInspection, WorktreePath,
  };

  struct LayoutGit(std::path::PathBuf);
  impl GitWorktreePort for LayoutGit {
    fn inspect_worktree(&mut self, _worktree: &WorktreePath) -> Result<WorktreeInspection, PortError> {
      Err(PortError::new(PortErrorKind::Unavailable, "not called in this test"))
    }
    fn prepare_child_worktree(&mut self, plan: &ChildWorktreePlan) -> Result<WorktreePath, PortError> {
      let orca_repo_id = if plan.repo.as_str() == "acme/alpha" {
        "00000000-0000-4000-8000-000000000000"
      } else {
        "00000000-0000-4000-8000-000000000002"
      };
      let path = self.0.join("w/worktrees").join(orca_repo_id).join(format!("ws-steal-{}", plan.task));
      fs::create_dir_all(&path).expect("worktree dir");
      Ok(WorktreePath::parse(&path).expect("worktree path"))
    }
    fn install_push_guard(
      &mut self,
      _worktree: &WorktreePath,
      _task: &TaskUlid,
      _epoch: FencingEpoch,
    ) -> Result<(), PortError> {
      Ok(())
    }
  }

  let busy_count = |core: &RuntimeCore<SqliteStore>, repo: &RepoId| {
    let view = core.view();
    let repo_key = view.interns().repo_key(repo).expect("repo key");
    let index = view.scheduler().find_pool_index(repo_key).expect("pool");
    view.scheduler().pools[index].busy_count()
  };

  for restart_after_reload in [false, true] {
    let dir = tempfile::Builder::new().prefix("wsr").tempdir_in("/tmp").expect("tempdir");
    let bin = bin_dir("\"run_1\"");
    let orca_script = "printf '%s\\n' \"$*\" >> \"${0%/*}/orca.log\"\n\
       case \"$*\" in \
         *'repo list'*) printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"repos\":[\
           {\"id\":\"00000000-0000-4000-8000-000000000000\",\"displayName\":\"alpha\"},\
           {\"id\":\"00000000-0000-4000-8000-000000000002\",\"displayName\":\"gamma\"}]}}\\n' ;; \
         *'task-list'*) printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"runId\":\"run_1\",\"count\":0,\"tasks\":[]}}\\n' ;; \
         *'worker-start'*) n=1; if [ -f \"${0%/*}/seq\" ]; then n=$(($(cat \"${0%/*}/seq\") + 1)); fi; \
           echo \"$n\" > \"${0%/*}/seq\"; \
           printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"dispatchId\":\"ctx_%s\"}}\\n' \"$n\" ;; \
         *) printf '{\"id\":\"r\",\"ok\":true,\"result\":{\"runId\":\"run_1\"}}\\n' ;; \
       esac";
    script(bin.path(), "orca", orca_script);
    let gate_path = bin.path().join("fake-gate");
    script(
      bin.path(),
      "fake-gate",
      "printf '%s\\n' \"$*\" >> \"${0%/*}/gate.log\"\n\
       if [ \"$1\" = \"record-start\" ] && [ -f \"${0%/*}/fail-record\" ]; then exit 1; fi\n\
       exit 0",
    );
    let search = OsString::from(bin.path());
    let gate_yaml = format!("  start_gate_command: {}\n", gate_path.display());
    let alpha_yaml = repo_yaml("acme/alpha", 0, "/srv/r0", "claude", "");
    let gamma_yaml = repo_yaml("acme/gamma", 2, "/srv/r2", "claude", "");
    let yaml_both = production_yaml(dir.path(), "", &gate_yaml, &(alpha_yaml + &gamma_yaml));
    let config_path = write_config(dir.path(), &yaml_both);
    let env = EnvSnapshot::default();
    let config_both = StartupOutcome::validate_config(&config_path, &env).expect("valid");
    let mut ports = ProductionPorts::assemble_with(&config_both, &socket(dir.path()), &search, None).expect("ports");
    let healthy = GlobalHostBudget {
      kern_num_files_ratio_permille: Permille::new(100).expect("permille"),
      max_kern_num_files_permille: Permille::new(900).expect("permille"),
      active_lean_builds: 0,
      max_lean_builds: 1,
      active_apalache_runs: 0,
      max_apalache_runs: 1,
    };
    let sample = HostBudgetSample {
      kern_num_files_ratio: Permille::new(100).expect("permille"),
      active_lean_builds: 0,
      active_apalache_runs: 0,
    };
    let mut core = StartupOutcome::boot(&config_path, &env, healthy).expect("boot");
    let driver = SyncDriver::new(config_path.clone(), env.clone());
    let mut github = FakeGitHub::new();
    let mut git = LayoutGit(dir.path().to_path_buf());
    let mut host = FakeHostBudget::new(sample);
    let mut notifier = FakeNotifier::new();
    let mut now = 1000_u64;

    // 1. acme/alpha のタスクを投入し、record-start 一時失敗で起動記録待ちにする。
    fs::write(bin.path().join("fail-record"), "").expect("fail-record");
    let alpha = RepoId::parse("acme/alpha").unwrap();
    let gamma = RepoId::parse("acme/gamma").unwrap();
    let drive = |core: &mut RuntimeCore<SqliteStore>,
                 ports: &mut ProductionPorts,
                 now: u64,
                 input: RuntimeInput,
                 github: &mut FakeGitHub,
                 git: &mut LayoutGit,
                 host: &mut FakeHostBudget,
                 notifier: &mut FakeNotifier| {
      let mut bundle = PortBundle { github, orca: ports.bundle().orca, git, host, notifier };
      let report = driver.drive(core, &mut bundle, &FakeClock::new(TimestampSecs::new(now)), input);
      assert!(report.fatal.is_none(), "{report:?}");
      report
    };
    drive(&mut core, &mut ports, now, RuntimeInput::Restarted, &mut github, &mut git, &mut host, &mut notifier);
    let enqueued = drive(
      &mut core,
      &mut ports,
      now,
      RuntimeInput::Control(ControlInput::Task(TaskControl::Enqueue {
        repo: alpha.clone(),
        linked_issues: vec![IssueNumber::new(10).unwrap()],
        parent_issue: None,
        blocked_by_issues: Vec::new(),
        priority: PriorityTier::Normal,
      })),
      &mut github,
      &mut git,
      &mut host,
      &mut notifier,
    );
    assert!(!enqueued.replies.is_empty());
    drive(
      &mut core,
      &mut ports,
      now,
      RuntimeInput::Timer(TimerInput::ScheduleRound),
      &mut github,
      &mut git,
      &mut host,
      &mut notifier,
    );
    let open_alpha = core.view().outbox().iter().any(|r| r.repo == alpha && r.is_launch());
    assert!(open_alpha, "alpha launch must remain open awaiting record_start");

    // 2. alpha のタスクを MQ に入れて worker を Idle にし、設定から acme/alpha を削除する。
    now += 10;
    drive(
      &mut core,
      &mut ports,
      now,
      RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(RepoSnapshot {
        repo: alpha.clone(),
        fetch_started_at: TimestampSecs::new(now),
        issues: vec![],
        pull_requests: vec![PullRequestSnapshot {
          number: PrNumber::new(10).unwrap(),
          closing_issues: vec![IssueNumber::new(10).unwrap()],
          state: ObservedGitHubState::InMergeQueue,
          updated_at: TimestampSecs::new(now),
          head_ref_name: Some("feat/10".into()),
        }],
      })),
      &mut github,
      &mut git,
      &mut host,
      &mut notifier,
    );
    assert_eq!(busy_count(&core, &alpha), 0, "alpha worker must be Idle");

    // 3. acme/alpha を設定から削除して再読込（＋必要なら再起動）する。
    let yaml_gamma_only = production_yaml(dir.path(), "", &gate_yaml, &gamma_yaml);
    write_config(dir.path(), &yaml_gamma_only);
    let config_gamma = StartupOutcome::validate_config(&config_path, &env).expect("valid");
    drive(
      &mut core,
      &mut ports,
      now,
      RuntimeInput::Config(ConfigInput::ReloadRequested),
      &mut github,
      &mut git,
      &mut host,
      &mut notifier,
    );
    ports = if restart_after_reload {
      core = StartupOutcome::boot(&config_path, &env, healthy).expect("reboot");
      let mut fresh = ProductionPorts::assemble_with(&config_gamma, &socket(dir.path()), &search, None).expect("fresh");
      drive(&mut core, &mut fresh, now, RuntimeInput::Restarted, &mut github, &mut git, &mut host, &mut notifier);
      fresh
    } else {
      ports.rebuild(&config_gamma).expect("rebuilt").expect("ports")
    };

    // 4. record-start 障害を解消し、alpha の記録完了と gamma のゲート起動再開を検証する。
    let before_recovery = fs::read_to_string(bin.path().join("gate.log")).unwrap_or_default().len();
    fs::remove_file(bin.path().join("fail-record")).expect("recover gate");
    now += RetrySchedule::MAX_BACKOFF_SECS;
    drive(
      &mut core,
      &mut ports,
      now,
      RuntimeInput::Timer(TimerInput::OutboxDue),
      &mut github,
      &mut git,
      &mut host,
      &mut notifier,
    );
    let still_open = core.view().outbox().iter().any(|r| r.repo == alpha && r.is_launch());
    assert!(!still_open, "restart={restart_after_reload}: alpha record_start must complete after repo removal");
    let gate_log = fs::read_to_string(bin.path().join("gate.log")).expect("gate.log");
    let after_recovery = &gate_log[before_recovery..];
    assert!(
      after_recovery.contains("record-start --repo alpha"),
      "restart={restart_after_reload}: post-recovery gate.log must record alpha: {after_recovery}"
    );
    let db = rusqlite::Connection::open(dir.path().join("s/worksteal.db")).expect("open sqlite");
    let status: String = db
      .query_row(
        "SELECT status FROM outbox_entries WHERE repo_id = 'acme/alpha' AND effect_type = 'SpawnWorker'",
        [],
        |row| row.get(0),
      )
      .expect("alpha launch row");
    assert_eq!(status, "delivered", "restart={restart_after_reload}: alpha launch row must be delivered");

    drive(
      &mut core,
      &mut ports,
      now,
      RuntimeInput::Control(ControlInput::Task(TaskControl::Enqueue {
        repo: gamma.clone(),
        linked_issues: vec![IssueNumber::new(20).unwrap()],
        parent_issue: None,
        blocked_by_issues: Vec::new(),
        priority: PriorityTier::Normal,
      })),
      &mut github,
      &mut git,
      &mut host,
      &mut notifier,
    );
    drive(
      &mut core,
      &mut ports,
      now,
      RuntimeInput::Timer(TimerInput::ScheduleRound),
      &mut github,
      &mut git,
      &mut host,
      &mut notifier,
    );
    assert_eq!(busy_count(&core, &gamma), 1, "restart={restart_after_reload}: gamma must resume gated launch");
    let gamma_status: String = db
      .query_row(
        "SELECT status FROM outbox_entries WHERE repo_id = 'acme/gamma' AND effect_type = 'SpawnWorker'",
        [],
        |row| row.get(0),
      )
      .expect("gamma launch row");
    assert_eq!(gamma_status, "delivered", "restart={restart_after_reload}: gamma launch row must be delivered");
    let gate_log_after_gamma = fs::read_to_string(bin.path().join("gate.log")).expect("gate.log");
    assert!(
      gate_log_after_gamma[before_recovery..].contains("record-start --repo gamma"),
      "restart={restart_after_reload}: gate.log must record gamma start: {}",
      &gate_log_after_gamma[before_recovery..]
    );
  }
}

/// 段階は CLI と設定の厳しい方（`dry_run` ＞ `observe` ＞ `production`）。観測モードは `orca.caller_handle` を求めない。
#[test]
fn the_effect_stage_is_the_stricter_of_the_flag_and_the_configuration() {
  let dir = tempfile::Builder::new().prefix("wsv").tempdir_in("/tmp").expect("tempdir");
  let repos = repo_yaml("acme/alpha", 0, "/srv/r0", "claude", "");
  for (configured, flag, expected) in [
    ("production", DaemonEffects::Observe, DaemonEffects::Observe),
    ("observe", DaemonEffects::Production, DaemonEffects::Observe),
    ("dry_run", DaemonEffects::Observe, DaemonEffects::DryRun),
    ("observe", DaemonEffects::DryRun, DaemonEffects::DryRun),
  ] {
    let yaml = production_yaml(dir.path(), "", "", &repos)
      .replace("daemon:\n", &format!("daemon:\n  effects: {configured}\n"))
      .replace("orca:\n  caller_handle: orca_session_id:test\n", "");
    let path = write_config(dir.path(), &yaml);
    let config = StartupOutcome::validate_config(&path, &EnvSnapshot::default()).expect("valid");
    assert_eq!(config.orca().caller_handle, None);
    let admitted = StartupSequence::admit(config, flag).map(|(_, effects)| effects).map_err(|o| o.stderr().to_string());
    assert_eq!(admitted, Ok(expected), "{configured} + {flag:?}");
  }
}
