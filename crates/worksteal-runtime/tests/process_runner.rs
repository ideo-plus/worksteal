//! `BoundedProcessRunner` の期限・出力上限・環境の遮断・プロセスグループの停止。

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use worksteal_runtime::{
  AbsoluteProgram, BoundedProcessRunner, EnvValue, EnvVarName, ProcessOutcome, ProcessSpec, SecretValue,
};

/// 負荷の高いホストでも誤検出しない上限。期限そのものは数百ミリ秒で指定する。
const GENEROUS: Duration = Duration::from_secs(10);

fn program(path: &str) -> AbsoluteProgram {
  AbsoluteProgram::new(Path::new(path)).expect("absolute")
}

fn shell(script: &str) -> ProcessSpec {
  let mut spec = ProcessSpec::new(program("/bin/sh"));
  spec.args = vec!["-c".into(), script.into()];
  spec
}

fn env(name: &str, value: EnvValue) -> (EnvVarName, EnvValue) {
  (EnvVarName::parse(name).expect("env name"), value)
}

/// `pid` が終わったか。いないときに加え、止められたが親（養子先）にまだ回収されていないゾンビも終わったとみなす。
/// `SIGKILL` の配送と後片付けは非同期なので、`GENEROUS` まで見直す。
fn terminated(pid: &str) -> bool {
  let until = Instant::now() + GENEROUS;
  loop {
    let output = Command::new("ps").args(["-o", "stat=", "-p", pid]).stderr(Stdio::null()).output().expect("ps");
    let stat = String::from_utf8_lossy(&output.stdout);
    if stat.trim().is_empty() || stat.trim_start().starts_with('Z') {
      return true;
    }
    if Instant::now() >= until {
      return false;
    }
    std::thread::sleep(Duration::from_millis(50));
  }
}

#[test]
fn collects_exit_code_and_both_streams() {
  let outcome = BoundedProcessRunner::run(&shell("printf out; printf err >&2; exit 3"));
  assert_eq!(
    outcome,
    ProcessOutcome::Exited { code: 3, stdout: b"out".to_vec(), stderr: b"err".to_vec(), truncated: false }
  );
}

#[test]
fn truncates_output_past_the_limit_without_stalling_the_child() {
  let mut spec = shell("head -c 1000000 /dev/zero; printf tail >&2");
  spec.stdout_limit = 1000;
  let ProcessOutcome::Exited { code, stdout, stderr, truncated } = BoundedProcessRunner::run(&spec) else {
    panic!("child should exit after its output is drained");
  };
  assert_eq!((code, stdout.len(), stderr.as_slice(), truncated), (0, 1000, &b"tail"[..], true));
}

#[test]
fn times_out_a_child_that_does_not_finish() {
  let mut spec = shell("sleep 30");
  spec.timeout = Duration::from_millis(300);
  let started = Instant::now();
  assert_eq!(BoundedProcessRunner::run(&spec), ProcessOutcome::TimedOut);
  assert!(started.elapsed() < GENEROUS);
}

#[test]
fn kills_the_whole_process_group_on_timeout() {
  let dir = tempfile::tempdir().expect("tempdir");
  let pid_file = dir.path().join("pid");
  let mut spec = shell(&format!("sleep 30 & echo $! > '{}'; wait", pid_file.display()));
  spec.timeout = Duration::from_millis(500);
  assert_eq!(BoundedProcessRunner::run(&spec), ProcessOutcome::TimedOut);
  let pid = std::fs::read_to_string(&pid_file).expect("grandchild pid");
  assert!(terminated(pid.trim()), "grandchild {pid} survived the group kill");
}

#[test]
fn returns_by_the_deadline_when_a_descendant_keeps_the_pipe_open() {
  let dir = tempfile::tempdir().expect("tempdir");
  let pid_file = dir.path().join("pid");
  let mut spec = shell(&format!("sleep 30 & echo $! > '{}'; exit 0", pid_file.display()));
  spec.timeout = Duration::from_millis(500);
  let started = Instant::now();
  assert_eq!(BoundedProcessRunner::run(&spec), ProcessOutcome::TimedOut);
  assert!(started.elapsed() < GENEROUS);
  // 子が先に終わっても回収前にグループを止めるので、パイプを握った同じグループの子孫も止まる。
  let pid = std::fs::read_to_string(&pid_file).expect("descendant pid");
  assert!(terminated(pid.trim()), "descendant {pid} survived after the leader exited");
}

#[test]
fn times_out_when_a_descendant_keeps_stdin_open_and_blocks_the_writer() {
  let dir = tempfile::tempdir().expect("tempdir");
  let pid_file = dir.path().join("pid");
  let mut spec =
    shell(&format!("exec 3<&0; sleep 30 <&3 >/dev/null 2>&1 & echo $! > '{}'; exit 0", pid_file.display()));
  spec.stdin = Some(vec![b'x'; 8 * 1024 * 1024]);
  spec.timeout = Duration::from_millis(500);
  let started = Instant::now();
  assert_eq!(BoundedProcessRunner::run(&spec), ProcessOutcome::TimedOut);
  assert!(started.elapsed() < GENEROUS);
  let pid = std::fs::read_to_string(&pid_file).expect("descendant pid");
  assert!(terminated(pid.trim()), "descendant {pid} holding stdin survived");
}

#[test]
fn passes_only_the_allowlisted_environment() {
  let mut spec = ProcessSpec::new(program("/usr/bin/env"));
  spec.env = vec![
    env("LANG", EnvValue::Plain("C".to_string())),
    env("GH_TOKEN", EnvValue::Secret(SecretValue::from_string("dummy-token".to_string()).expect("secret"))),
  ];
  let ProcessOutcome::Exited { code: 0, stdout, .. } = BoundedProcessRunner::run(&spec) else {
    panic!("env should exit 0");
  };
  let mut lines: Vec<&str> = std::str::from_utf8(&stdout).expect("utf8").lines().collect();
  lines.sort_unstable();
  assert_eq!(lines, vec!["GH_TOKEN=dummy-token", "LANG=C"]);
}

#[test]
fn feeds_stdin_and_defaults_to_an_empty_input() {
  let mut spec = ProcessSpec::new(program("/bin/cat"));
  spec.stdin = Some(b"spec body".to_vec());
  assert!(
    matches!(BoundedProcessRunner::run(&spec), ProcessOutcome::Exited { code: 0, stdout, .. } if stdout == b"spec body")
  );
  spec.stdin = None;
  spec.timeout = Duration::from_secs(5);
  assert!(
    matches!(BoundedProcessRunner::run(&spec), ProcessOutcome::Exited { code: 0, stdout, .. } if stdout.is_empty())
  );
}

#[test]
fn a_child_that_ignores_stdin_does_not_block_the_parent() {
  let mut spec = shell("exit 0");
  spec.stdin = Some(vec![b'x'; 8 * 1024 * 1024]);
  let started = Instant::now();
  assert!(matches!(BoundedProcessRunner::run(&spec), ProcessOutcome::Exited { code: 0, .. }));
  assert!(started.elapsed() < GENEROUS);
}

#[test]
fn reports_signals_and_spawn_failures() {
  assert_eq!(BoundedProcessRunner::run(&shell("kill -9 $$")), ProcessOutcome::Signaled);
  let missing = ProcessSpec::new(program("/nonexistent/worksteal-test-program"));
  assert_eq!(BoundedProcessRunner::run(&missing), ProcessOutcome::SpawnFailed(std::io::ErrorKind::NotFound));
}

#[test]
fn runs_in_the_requested_directory() {
  let dir = tempfile::tempdir().expect("tempdir");
  let mut spec = ProcessSpec::new(program("/bin/pwd"));
  spec.args = vec!["-P".into()];
  spec.cwd = Some(dir.path().to_path_buf());
  let ProcessOutcome::Exited { code: 0, stdout, .. } = BoundedProcessRunner::run(&spec) else { panic!("pwd") };
  let expected = dir.path().canonicalize().expect("canonical");
  assert_eq!(String::from_utf8(stdout).expect("utf8").trim_end(), expected.to_str().expect("utf8 path"));
}
