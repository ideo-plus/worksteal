//! 期限・出力上限・環境の許可リストを守ってサブプロセスを実行する。

use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::{ProcessOutcome, ProcessSpec};

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const READ_CHUNK: usize = 8 * 1024;
const MAX_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
const KILL_PROGRAMS: [&str; 2] = ["/bin/kill", "/usr/bin/kill"];

/// 有界サブプロセス実行器（状態なし）。
///
/// - 親の環境を引き継がず（`env_clear`）、指定の許可リストだけを渡す。
/// - 子を新しいプロセスグループに置き、期限を過ぎたらグループごと `SIGKILL` で止めて回収する。
///   グループへは `/bin/kill`・`/usr/bin/kill` のうち存在するものをこの順に使い、`-s KILL -- -<pgid>` を送る。
///   どちらも使えない（存在しないか送信に失敗した）ときだけ、子だけを止める。
///   `setsid` で別のグループへ抜けた子孫は止められない。
/// - 標準出力・標準エラーは切り離したスレッドが上限まで保持し、超えた分は読み捨てる（パイプを詰まらせない）。
///   親は読み取りスレッドを待たずに期限で戻る。
/// - 引数・出力の本文はどこにも記録しない。
#[derive(Debug, Clone, Copy, Default)]
pub struct BoundedProcessRunner;

/// 読み取りスレッドが返す 1 本の出力。
struct Captured {
  bytes: Vec<u8>,
  truncated: bool,
}

impl Captured {
  const fn lost() -> Self {
    Self { bytes: Vec::new(), truncated: true }
  }
}

/// 期限までの待機の結果。
enum WaitResult {
  Exited(ExitStatus),
  Deadline,
  Failed(io::ErrorKind),
}

impl BoundedProcessRunner {
  /// `spec` を実行し、期限内に結果を返す。
  pub fn run(spec: &ProcessSpec) -> ProcessOutcome {
    let start = Instant::now();
    let deadline = start.checked_add(spec.timeout.min(MAX_TIMEOUT)).unwrap_or(start);
    let mut child = match build_command(spec).spawn() {
      | Ok(child) => child,
      | Err(error) => return ProcessOutcome::SpawnFailed(error.kind()),
    };
    if let (Some(sink), Some(data)) = (child.stdin.take(), spec.stdin.as_ref()) {
      spawn_writer(sink, data.clone());
    }
    let stdout = child.stdout.take().map(|source| spawn_reader(source, spec.stdout_limit));
    let stderr = child.stderr.take().map(|source| spawn_reader(source, spec.stderr_limit));
    match wait_until(&mut child, deadline) {
      | WaitResult::Exited(status) => finish(&mut child, status, stdout, stderr, deadline),
      | WaitResult::Deadline => {
        terminate(&mut child);
        ProcessOutcome::TimedOut
      },
      | WaitResult::Failed(kind) => {
        terminate(&mut child);
        ProcessOutcome::SpawnFailed(kind)
      },
    }
  }
}

fn build_command(spec: &ProcessSpec) -> Command {
  let mut command = Command::new(spec.program.as_path());
  command.args(&spec.args).env_clear();
  for (name, value) in &spec.env {
    command.env(name.as_str(), value.as_os_str());
  }
  if let Some(cwd) = &spec.cwd {
    command.current_dir(cwd);
  }
  let stdin = if spec.stdin.is_some() { Stdio::piped() } else { Stdio::null() };
  command.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
  command
}

fn spawn_writer(mut sink: ChildStdin, data: Vec<u8>) {
  // 子が入力を読まなくても親を止めないよう、書き込みは切り離したスレッドで行う。起動に失敗したら入力は空になる。
  let _ = thread::Builder::new().name("process-stdin".to_string()).spawn(move || {
    let _ = sink.write_all(&data);
  });
}

fn spawn_reader<R: Read + Send + 'static>(source: R, limit: usize) -> Receiver<Captured> {
  let (sender, receiver) = mpsc::sync_channel(1);
  // 起動に失敗すると送信側が捨てられ、受信側は切断として「失われた出力」を受け取る。
  let _ = thread::Builder::new().name("process-output".to_string()).spawn(move || {
    let _ = sender.send(read_capped(source, limit));
  });
  receiver
}

fn read_capped<R: Read>(mut source: R, limit: usize) -> Captured {
  let mut bytes = Vec::new();
  let mut truncated = false;
  let mut chunk = [0u8; READ_CHUNK];
  loop {
    match read_chunk(&mut source, &mut chunk) {
      | Ok(0) => break,
      | Ok(read) => {
        let keep = read.min(limit.saturating_sub(bytes.len()));
        bytes.extend_from_slice(chunk.get(..keep).unwrap_or_default());
        truncated |= keep < read;
      },
      | Err(error) if error.kind() == io::ErrorKind::Interrupted => {},
      | Err(_) => {
        truncated = true;
        break;
      },
    }
  }
  Captured { bytes, truncated }
}

fn read_chunk<R: Read>(source: &mut R, chunk: &mut [u8]) -> io::Result<usize> {
  source.read(chunk)
}

fn wait_until(child: &mut Child, deadline: Instant) -> WaitResult {
  loop {
    match child.try_wait() {
      | Ok(Some(status)) => return WaitResult::Exited(status),
      | Ok(None) => {},
      | Err(error) => return WaitResult::Failed(error.kind()),
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
      return WaitResult::Deadline;
    }
    thread::sleep(POLL_INTERVAL.min(remaining));
  }
}

fn finish(
  child: &mut Child,
  status: ExitStatus,
  stdout: Option<Receiver<Captured>>,
  stderr: Option<Receiver<Captured>>,
  deadline: Instant,
) -> ProcessOutcome {
  let (Some(out), Some(err)) = (collect(stdout, deadline), collect(stderr, deadline)) else {
    // 子は終わったが、出力を開いたままの子孫がいて期限までに読み切れなかった。
    terminate(child);
    return ProcessOutcome::TimedOut;
  };
  match status.code() {
    | Some(code) => {
      ProcessOutcome::Exited { code, stdout: out.bytes, stderr: err.bytes, truncated: out.truncated || err.truncated }
    },
    | None => ProcessOutcome::Signaled,
  }
}

fn collect(receiver: Option<Receiver<Captured>>, deadline: Instant) -> Option<Captured> {
  let Some(receiver) = receiver else { return Some(Captured::lost()) };
  match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
    | Ok(captured) => Some(captured),
    | Err(RecvTimeoutError::Timeout) => None,
    | Err(RecvTimeoutError::Disconnected) => Some(Captured::lost()),
  }
}

fn terminate(child: &mut Child) {
  if !kill_group(child.id()) {
    let _ = child.kill();
  }
  let _ = child.wait();
}

fn kill_group(pgid: u32) -> bool {
  existing_programs(&KILL_PROGRAMS).any(|program| send_group_kill(program, pgid))
}

fn existing_programs(candidates: &'static [&'static str]) -> impl Iterator<Item = &'static Path> {
  candidates.iter().map(Path::new).filter(|program| program.is_file())
}

fn send_group_kill(program: &Path, pgid: u32) -> bool {
  Command::new(program)
    .args(["-s", "KILL", "--"])
    .arg(format!("-{pgid}"))
    .env_clear()
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .status()
    .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use super::existing_programs;

  #[test]
  fn kill_candidates_skip_missing_paths_and_keep_their_order() {
    let found: Vec<&Path> = existing_programs(&["/nonexistent/kill", "/bin/sh", "/bin", "/bin/cat"]).collect();
    assert_eq!(found, [Path::new("/bin/sh"), Path::new("/bin/cat")]);
    assert_eq!(existing_programs(&["/nonexistent/kill"]).count(), 0);
  }
}
