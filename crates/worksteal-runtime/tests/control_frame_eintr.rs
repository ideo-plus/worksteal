//! `ControlFrame::read_line` は、読み取りがシグナルで割り込まれても（`EINTR`）期限まで読み直し、`Interrupted` を
//! 返さない。
//!
//! Linux では、`SO_RCVTIMEO` を設定したソケットの読み取りは `SA_RESTART` 付きのハンドラ（signal-hook が置く）でも
//! `EINTR` で返る（signal(7)）。macOS は再開するので、この試験は Linux だけで確かめる。
//!
//! プロセスへ送ったシグナルを読み手のスレッドが確実に受けるよう、libtest を使わずスレッド 1 本で動かす
//! （`Cargo.toml` の `harness = false`）。シグナルを送る子プロセスは、この試験プロセスの pid だけを宛先にする。

#[cfg(target_os = "linux")]
fn main() {
  use std::os::unix::net::UnixStream;
  use std::process::Command;
  use std::sync::Arc;
  use std::sync::atomic::{AtomicBool, Ordering};
  use std::time::{Duration, Instant};

  use signal_hook::consts::SIGUSR1;
  use worksteal_runtime::ControlFrame;

  const ROUNDS: usize = 3;
  const DEADLINE: Duration = Duration::from_secs(1);

  let threads = std::fs::read_to_string("/proc/self/status")
    .expect("/proc/self/status")
    .lines()
    .find_map(|line| line.strip_prefix("Threads:").map(|count| count.trim().to_string()));
  assert_eq!(threads.as_deref(), Some("1"), "the signal must reach the only thread, the reader");

  let received = Arc::new(AtomicBool::new(false));
  signal_hook::flag::register(SIGUSR1, Arc::clone(&received)).expect("register SIGUSR1");
  let pid = std::process::id().to_string();
  for round in 0..ROUNDS {
    received.store(false, Ordering::SeqCst);
    let (_writer, mut reader) = UnixStream::pair().expect("pair");
    let mut sender = Command::new("sh")
      .args(["-c", "sleep 0.3; kill -USR1 \"$0\"", pid.as_str()])
      .spawn()
      .expect("spawn the signal sender");
    let started = Instant::now();
    let read = ControlFrame::read_line(&mut reader, DEADLINE).map_err(|error| error.kind());
    let elapsed = started.elapsed();
    let status = sender.wait().expect("reap the signal sender");
    assert!(status.success(), "round {round}: kill failed: {status}");
    assert!(received.load(Ordering::SeqCst), "round {round}: SIGUSR1 was not delivered");
    assert_eq!(read.err(), Some(std::io::ErrorKind::TimedOut), "round {round}: after {elapsed:?}");
    assert!(elapsed >= DEADLINE, "round {round}: returned after {elapsed:?}, before the deadline");
  }
  eprintln!("control_frame_eintr: {ROUNDS} interrupted reads waited for the deadline");
}

#[cfg(not(target_os = "linux"))]
fn main() {
  eprintln!("control_frame_eintr: skipped (Linux only)");
}
