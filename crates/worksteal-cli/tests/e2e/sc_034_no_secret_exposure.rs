//! SC-034（設計書 §4.4）：3 つの 32 文字の乱数の番兵（Webhook の秘密・`GH_TOKEN`・無関係な環境変数）を
//! 実バイナリの `daemon`・`/metrics`・正誤の署名の Webhook・`status --json`・不正な `reload`・`doctor`・
//! `validate-config`・`launchd-plist`・`SIGTERM` に通し、どの出力・応答・DB のバイト列・偽のコマンドが受け取った
//! 引数にも、番兵の生の値・base64・16 進が 1 度も現れないことを確かめる。偽の `gh` にだけ `GH_TOKEN` が渡る。

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::support::{
  BIN, ConfigSpec, Daemon, REPO, SYSTEM_PATH, Scratch, bytes, code, fake_commands, stderr, wait_for, worksteal,
  write_config,
};

const SECRET_ENV: &str = "WS_E2E_WEBHOOK_SECRET";
const TOKEN_ENV: &str = "WS_E2E_GH_TOKEN";
const UNRELATED_ENV: &str = "WS_E2E_UNRELATED";

fn sentinel() -> String {
  let mut raw = [0u8; 32];
  fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut raw)).expect("urandom");
  const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
  raw.iter().map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()])).collect()
}

fn base64(input: &[u8]) -> String {
  const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut out = String::new();
  for chunk in input.chunks(3) {
    let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
    let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
    for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
      if i <= chunk.len() {
        out.push(char::from(TABLE[((n >> shift) & 63) as usize]));
      }
    }
  }
  out
}

/// 番兵の生の値・base64（3 通りのずれで、前後の文字に左右されない中央部分）・16 進（大文字・小文字）。
fn forms(secret: &str) -> Vec<String> {
  let mut forms = vec![secret.to_string(), hex(secret.as_bytes()), hex(secret.as_bytes()).to_uppercase()];
  for skip in 0..3 {
    let encoded = base64(&secret.as_bytes()[skip..]);
    forms.push(encoded[4..encoded.len() - 4].to_string());
  }
  forms
}

fn hex(input: &[u8]) -> String {
  input.iter().map(|b| format!("{b:02x}")).collect()
}

fn free_ports() -> (u16, u16) {
  let bind = || TcpListener::bind("127.0.0.1:0").expect("bind");
  let (webhook, metrics) = (bind(), bind());
  (webhook.local_addr().expect("webhook").port(), metrics.local_addr().expect("metrics").port())
}

fn http(port: u16, request: &str, body: &[u8]) -> String {
  let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
  stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
  stream.write_all(request.as_bytes()).expect("head");
  stream.write_all(body).expect("body");
  let mut response = String::new();
  let _ = stream.read_to_string(&mut response);
  response
}

fn hmac_hex(secret: &str, body: &[u8]) -> String {
  let mut child = Command::new("openssl")
    .args(["dgst", "-sha256", "-hmac", secret])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .expect("openssl");
  child.stdin.take().expect("stdin").write_all(body).expect("write");
  let output = child.wait_with_output().expect("openssl output");
  String::from_utf8_lossy(&output.stdout).trim().rsplit(' ').next().expect("digest").to_string()
}

fn webhook(port: u16, signature: &str, delivery: &str) -> String {
  let body = br#"{"action":"ping"}"#;
  let head = format!(
    "POST /webhook HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
     X-GitHub-Event: ping\r\nX-GitHub-Delivery: {delivery}\r\nX-Hub-Signature-256: sha256={signature}\r\n\
     Connection: close\r\n\r\n",
    body.len()
  );
  http(port, &head, body)
}

/// 制御ソケットへ生の 1 行を送り、生の応答を返す。
fn raw_control(socket: &Path, line: &str) -> String {
  let mut stream = UnixStream::connect(socket).expect("control socket");
  stream.write_all(format!("{line}\n").as_bytes()).expect("request");
  let mut response = String::new();
  BufReader::new(stream).read_line(&mut response).expect("response");
  response
}

struct Captured(Vec<(String, Vec<u8>)>);

impl Captured {
  fn add(&mut self, label: &str, bytes: impl Into<Vec<u8>>) {
    let bytes = bytes.into();
    assert!(!bytes.is_empty(), "the capture `{label}` is not empty");
    self.0.push((label.to_string(), bytes));
  }

  fn assert_free_of(&self, secrets: &[&str]) {
    for secret in secrets {
      for form in forms(secret) {
        for (label, bytes) in &self.0 {
          let found = bytes.windows(form.len()).any(|w| w == form.as_bytes());
          assert!(!found, "a sentinel form leaked into `{label}`");
        }
      }
    }
  }
}

#[test]
fn sc_034_secrets_never_reach_outputs_logs_metrics_responses_storage_or_child_arguments() {
  let (secret, token, unrelated) = (sentinel(), sentinel(), sentinel());
  let dir = Scratch::new();
  let (webhook_port, metrics_port) = free_ports();
  let extra = format!(
    "webhook:\n  port: {webhook_port}\n  secret_env: {SECRET_ENV}\npolling:\n  auth_source: token_env\n  \
     token_env: {TOKEN_ENV}\nmetrics:\n  port: {metrics_port}\n"
  );
  let config = write_config(&dir, &ConfigSpec { production: true, extra: &extra, repo_extra: "" });
  let config_arg = config.display().to_string();
  let (bin, log) = fake_commands(&dir);
  let env = [(SECRET_ENV, secret.as_str()), (TOKEN_ENV, token.as_str()), (UNRELATED_ENV, unrelated.as_str())];
  let cli = |args: &[&str]| worksteal(&dir, Some(&bin), &env).args(args).output().expect("cli");
  let mut captured = Captured(Vec::new());

  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &env), false);
  let socket = daemon.socket_arg();
  let enqueue = cli(&["enqueue", "--socket", &socket, "--repo", REPO, "--issues", "41"]);
  assert_eq!(code(&enqueue), 0);
  captured.add("enqueue stdout", enqueue.stdout);
  let called = wait_for(Duration::from_secs(20), || log.join("gh.env").exists());
  assert!(called, "the daemon ran gh (GitHub polling)");

  let metrics = http(metrics_port, "GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", b"");
  assert!(metrics.starts_with("HTTP/1.1 200") && metrics.contains("worksteal_"), "{metrics}");
  captured.add("/metrics", metrics);
  let good = webhook(webhook_port, &hmac_hex(&secret, br#"{"action":"ping"}"#), "e2e-delivery-1");
  let bad = webhook(webhook_port, &hex(&[0u8; 32]), "e2e-delivery-2");
  assert!(good.starts_with("HTTP/1.1 202"), "a correct signature is accepted: {good}");
  assert!(bad.starts_with("HTTP/1.1 401"), "a wrong signature is refused: {bad}");
  captured.add("webhook responses", format!("{good}{bad}"));

  let status = cli(&["status", "--socket", &socket, "--json"]);
  assert_eq!(code(&status), 0);
  captured.add("status --json", status.stdout);
  captured.add("raw status", raw_control(&daemon.socket, r#"{"v":1,"id":"raw-1","cmd":"status","args":{}}"#));

  let valid_yaml = fs::read_to_string(&config).expect("config");
  let poisoned = valid_yaml
    .replace("  tick_interval_sec: 1\n", &format!("  tick_interval_sec: 1\n  log_level: {unrelated}{secret}\n"));
  let poisoned = poisoned.replace("    max_workers: 2\n", &format!("    max_workers: {token}\n"));
  fs::write(&config, &poisoned).expect("poison");
  let reload = cli(&["reload", "--socket", &socket]);
  assert_eq!(code(&reload), 2, "the type-mismatched reload is a configuration error");
  captured.add("reload stderr", reload.stderr);
  captured.add("raw reload", raw_control(&daemon.socket, r#"{"v":1,"id":"raw-2","cmd":"reload","args":{}}"#));
  let validate = cli(&["validate-config", "--config", &config_arg, "--json"]);
  assert_eq!(code(&validate), 2);
  captured.add("validate-config --json", validate.stdout);
  let validate_text = cli(&["validate-config", "--config", &config_arg]);
  captured.add("validate-config stderr", validate_text.stderr);
  let doctor_invalid = cli(&["doctor", "--config", &config_arg, "--json"]);
  assert_eq!(code(&doctor_invalid), 2, "only configuration violations");
  captured.add("doctor on the invalid config", doctor_invalid.stdout);
  fs::write(&config, &valid_yaml).expect("restore");

  let offline =
    worksteal(&dir, None, &[]).args(["status", "--offline", "--config", &config_arg]).output().expect("offline");
  assert_eq!(code(&offline), 0, "--offline needs no secret in the environment: {}", stderr(&offline));
  captured.add("status --offline", offline.stdout);
  let doctor = cli(&["doctor", "--config", &config_arg]);
  captured.add("doctor", doctor.stdout);
  let plist = cli(&["launchd-plist", "--config", &config_arg, "--binary", BIN, "--path", SYSTEM_PATH]);
  assert_eq!(code(&plist), 0);
  captured.add("launchd-plist", plist.stdout);

  let (out_path, err_path) = (daemon.stdout_path.clone(), daemon.stderr_path.clone());
  assert_eq!(daemon.stop(), 0, "SIGTERM stops the daemon cleanly");
  captured.add("daemon stderr", bytes(&err_path));
  captured.0.push(("daemon stdout".into(), bytes(&out_path)));
  for suffix in ["", "-wal", "-shm"] {
    let path = dir.join(&format!("s/ws.db{suffix}"));
    captured.0.push((format!("database{suffix}"), bytes(&path)));
  }
  captured.add("database", bytes(&dir.join("s/ws.db")));
  for entry in fs::read_dir(&log).expect("log").filter_map(Result::ok) {
    let name = entry.file_name().to_string_lossy().into_owned();
    let content = fs::read(entry.path()).expect("log file");
    if name.ends_with(".args") {
      captured.add(&format!("arguments of {name}"), content);
    } else if name != "gh.env" {
      captured.add(&format!("environment of {name}"), content);
    }
  }
  captured.assert_free_of(&[&secret, &token, &unrelated]);

  let gh_env = fs::read_to_string(log.join("gh.env")).expect("gh env");
  assert!(gh_env.lines().any(|line| line == format!("GH_TOKEN={token}")), "gh receives GH_TOKEN");
  assert!(!gh_env.contains(&secret) && !gh_env.contains(&unrelated), "gh receives nothing else");
  let orca_env = fs::read_to_string(log.join("orca.env")).expect("orca env");
  assert!(!orca_env.contains("GH_TOKEN="), "orca has no GH_TOKEN");
}

/// `git` は割当（作業ツリーの用意）で呼ばれる。割当にはホスト資源の標本（macOS の `sysctl kern.num_files`）が要る
/// ので、`git` が受け取る引数と環境の検査は macOS でだけ走らせ、ほかの OS では ignored と表示する（REV47-005）。
#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "requires macOS host budget probe")]
fn sc_034_git_receives_no_secret_on_a_macos_host() {
  let (secret, token, unrelated) = (sentinel(), sentinel(), sentinel());
  let dir = Scratch::new();
  let extra = format!(
    "webhook:\n  enabled: false\n  secret_env: {SECRET_ENV}\npolling:\n  auth_source: token_env\n  \
     token_env: {TOKEN_ENV}\nmetrics:\n  enabled: false\n"
  );
  write_config(&dir, &ConfigSpec { production: true, extra: &extra, repo_extra: "" });
  let (bin, log) = fake_commands(&dir);
  let env = [(SECRET_ENV, secret.as_str()), (TOKEN_ENV, token.as_str()), (UNRELATED_ENV, unrelated.as_str())];
  let daemon = Daemon::start(&dir, worksteal(&dir, Some(&bin), &env), false);
  let socket = daemon.socket_arg();
  let enqueue = worksteal(&dir, Some(&bin), &env)
    .args(["enqueue", "--socket", &socket, "--repo", REPO, "--issues", "42"])
    .output()
    .expect("enqueue");
  assert_eq!(code(&enqueue), 0, "{}", stderr(&enqueue));
  let called = wait_for(Duration::from_secs(20), || log.join("git.env").exists());
  assert!(called, "the daemon ran git (worktree preparation)");
  assert_eq!(daemon.stop(), 0);
  let mut captured = Captured(Vec::new());
  captured.add("arguments of git", bytes(&log.join("git.args")));
  captured.add("environment of git", bytes(&log.join("git.env")));
  captured.assert_free_of(&[&secret, &token, &unrelated]);
  let git_env = fs::read_to_string(log.join("git.env")).expect("git env");
  assert!(!git_env.contains("GH_TOKEN="), "git has no GH_TOKEN");
}
