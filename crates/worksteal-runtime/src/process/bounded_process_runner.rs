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
/// `ETXTBSY` での起動の試行回数の上限と、n 回目の失敗の後に待つ時間（n 倍）。
const BUSY_ATTEMPTS: u32 = 10;
const BUSY_BACKOFF: Duration = Duration::from_millis(10);

/// 有界サブプロセス実行器（状態なし）。
///
/// - 親の環境を引き継がず（`env_clear`）、指定の許可リストだけを渡す。
/// - 子を新しいプロセスグループに置き、期限を過ぎたらグループごと `SIGKILL` で止めて回収する。
///   グループへは `/bin/kill`・`/usr/bin/kill` のうち存在するものをこの順に使い、`-s KILL -- -<pgid>` を送る。
///   どちらも使えない（存在しないか送信に失敗した）ときだけ、子だけを止める。
///   `setsid` で別のグループへ抜けた子孫は止められない。
/// - グループへのシグナルは子を回収する前にだけ送る。標準出力・標準エラーの終端と標準入力の書き込み完了を
///   期限まで待ってから子を回収するので、子が先に終わってもゾンビとして PID（＝プロセスグループ ID）を押さえたままになり、
///   期限切れの停止が再利用された無関係のグループに届かない。
/// - 標準出力・標準エラーは切り離したスレッドが上限まで保持し、超えた分は読み捨てる（パイプを詰まらせない）。
/// - 標準入力は切り離したスレッドが書き込み、その完了も期限まで追跡する。スレッドを起動できなければ子を止めて
///   `SpawnFailed` を返す（入力を渡せないまま空の入力で走らせない）。
/// - 起動が `ETXTBSY`（`ExecutableFileBusy`）で失敗したら、少し待って期限内で数回だけやり直す。別スレッドが
///   実行ファイルを書き込み中に `fork` すると書き込みの記述子が一瞬引き継がれる競合で、`execve` は走っていない。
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

/// 標準入力の書き込みスレッドを起動し、書き終えた（または書けなくなった）ことを知らせる受け口を返す。
type WriterSpawn = fn(ChildStdin, Vec<u8>) -> io::Result<Receiver<()>>;

impl BoundedProcessRunner {
  /// `spec` を実行し、期限内に結果を返す。
  pub fn run(spec: &ProcessSpec) -> ProcessOutcome {
    run_with(spec, spawn_writer)
  }
}

fn run_with(spec: &ProcessSpec, writer_spawn: WriterSpawn) -> ProcessOutcome {
  let start = Instant::now();
  let deadline = start.checked_add(spec.timeout.min(MAX_TIMEOUT)).unwrap_or(start);
  let mut command = build_command(spec);
  let mut child = match spawn_retrying_busy(deadline, || command.spawn()) {
    | Ok(child) => child,
    | Err(error) => return ProcessOutcome::SpawnFailed(error.kind()),
  };
  let writer = match start_writer(&mut child, spec, writer_spawn) {
    | Ok(writer) => writer,
    | Err(error) => {
      terminate(&mut child);
      return ProcessOutcome::SpawnFailed(error.kind());
    },
  };
  let stdout = child.stdout.take().map(|source| spawn_reader(source, spec.stdout_limit));
  let stderr = child.stderr.take().map(|source| spawn_reader(source, spec.stderr_limit));
  // 子はまだ回収していない。ここで期限を過ぎても、グループ ID は子が押さえているので止めてよい。
  let (Some(out), Some(err)) = (collect(stdout, deadline), collect(stderr, deadline)) else {
    terminate(&mut child);
    return ProcessOutcome::TimedOut;
  };
  if !writer_finished(writer, deadline) {
    terminate(&mut child);
    return ProcessOutcome::TimedOut;
  }
  match wait_until(&mut child, deadline) {
    | WaitResult::Exited(status) => outcome(status, out, err),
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

/// `attempt` が `ExecutableFileBusy` で失敗する間、`BUSY_ATTEMPTS` 回まで、期限を越えない範囲で待ってやり直す。
fn spawn_retrying_busy<T>(deadline: Instant, mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
  let mut failures = 0;
  loop {
    let error = match attempt() {
      | Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy => error,
      | other => return other,
    };
    failures += 1;
    let remaining = deadline.saturating_duration_since(Instant::now());
    if failures >= BUSY_ATTEMPTS || remaining.is_zero() {
      return Err(error);
    }
    thread::sleep(BUSY_BACKOFF.saturating_mul(failures).min(remaining));
  }
}

fn start_writer(child: &mut Child, spec: &ProcessSpec, writer_spawn: WriterSpawn) -> io::Result<Option<Receiver<()>>> {
  match (child.stdin.take(), spec.stdin.as_ref()) {
    | (Some(sink), Some(data)) => writer_spawn(sink, data.clone()).map(Some),
    | _ => Ok(None),
  }
}

fn spawn_writer(mut sink: ChildStdin, data: Vec<u8>) -> io::Result<Receiver<()>> {
  let (sender, receiver) = mpsc::sync_channel(1);
  // 子が入力を読まなくても親を止めないよう、書き込みは切り離したスレッドで行う。
  // 子が入力を閉じれば書き込みは失敗して終わる。どちらでも入力を閉じてから完了を知らせる。
  thread::Builder::new().name("process-stdin".to_string()).spawn(move || {
    let _ = sink.write_all(&data);
    drop(sink);
    let _ = sender.send(());
  })?;
  Ok(receiver)
}

/// 書き込みスレッドが期限までに終わったか。入力を渡さないとき、スレッドが消えたときも終わったとみなす。
fn writer_finished(writer: Option<Receiver<()>>, deadline: Instant) -> bool {
  let Some(writer) = writer else { return true };
  !matches!(writer.recv_timeout(deadline.saturating_duration_since(Instant::now())), Err(RecvTimeoutError::Timeout))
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

fn outcome(status: ExitStatus, out: Captured, err: Captured) -> ProcessOutcome {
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

/// 回収前の子のプロセスグループを止めて回収する。回収済みの子には呼ばない（グループ ID が再利用され得る）。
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
  use std::io;
  use std::path::Path;
  use std::process::ChildStdin;
  use std::sync::mpsc::Receiver;
  use std::time::{Duration, Instant};

  use super::{BUSY_ATTEMPTS, existing_programs, run_with, spawn_retrying_busy};
  use crate::{AbsoluteProgram, ProcessOutcome, ProcessSpec};

  fn writer_cannot_start(_: ChildStdin, _: Vec<u8>) -> io::Result<Receiver<()>> {
    Err(io::ErrorKind::WouldBlock.into())
  }

  #[test]
  fn a_writer_that_cannot_start_fails_the_run_instead_of_feeding_an_empty_input() {
    let mut spec = ProcessSpec::new(AbsoluteProgram::new(Path::new("/bin/cat")).expect("absolute"));
    spec.stdin = Some(b"spec body".to_vec());
    spec.timeout = Duration::from_secs(30);
    let started = Instant::now();
    assert_eq!(run_with(&spec, writer_cannot_start), ProcessOutcome::SpawnFailed(io::ErrorKind::WouldBlock));
    assert!(started.elapsed() < Duration::from_secs(10), "the child must be stopped, not awaited");
  }

  fn busy_until(clears_after: u32) -> (impl FnMut() -> io::Result<u32>, std::rc::Rc<std::cell::Cell<u32>>) {
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = calls.clone();
    let attempt = move || {
      counter.set(counter.get() + 1);
      if counter.get() > clears_after { Ok(counter.get()) } else { Err(io::ErrorKind::ExecutableFileBusy.into()) }
    };
    (attempt, calls)
  }

  #[test]
  fn a_busy_executable_is_retried_until_it_clears() {
    let deadline = Instant::now() + Duration::from_secs(30);
    let (attempt, calls) = busy_until(3);
    assert_eq!(spawn_retrying_busy(deadline, attempt).expect("spawned"), 4);
    assert_eq!(calls.get(), 4);
  }

  #[test]
  fn a_busy_executable_that_never_clears_fails_after_the_attempt_limit() {
    let deadline = Instant::now() + Duration::from_secs(30);
    let (attempt, calls) = busy_until(u32::MAX);
    let error = spawn_retrying_busy(deadline, attempt).expect_err("still busy");
    assert_eq!(error.kind(), io::ErrorKind::ExecutableFileBusy);
    assert_eq!(calls.get(), BUSY_ATTEMPTS);
  }

  #[test]
  fn busy_retries_stop_at_the_deadline_and_other_errors_are_not_retried() {
    let (attempt, calls) = busy_until(u32::MAX);
    assert!(spawn_retrying_busy(Instant::now(), attempt).is_err());
    assert_eq!(calls.get(), 1, "no retry past the deadline");
    let mut other = 0;
    let result = spawn_retrying_busy(Instant::now() + Duration::from_secs(30), || {
      other += 1;
      Err::<(), _>(io::Error::from(io::ErrorKind::NotFound))
    });
    assert_eq!(result.err().map(|e| e.kind()), Some(io::ErrorKind::NotFound));
    assert_eq!(other, 1);
  }

  #[test]
  fn kill_candidates_skip_missing_paths_and_keep_their_order() {
    let found: Vec<&Path> = existing_programs(&["/nonexistent/kill", "/bin/sh", "/bin", "/bin/cat"]).collect();
    assert_eq!(found, [Path::new("/bin/sh"), Path::new("/bin/cat")]);
    assert_eq!(existing_programs(&["/nonexistent/kill"]).count(), 0);
  }
}
