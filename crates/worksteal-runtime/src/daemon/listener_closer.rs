//! 受信口へ停止を知らせる口。ループは停止の要求を受けた時点でこれを呼び、新規の受付を先に閉じる（REV46-004）。

use std::net::{SocketAddr, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

/// 停止を知らせた後に `accept` を起こす相手。
#[derive(Debug, Clone)]
pub(super) enum Wake {
  Tcp(SocketAddr),
  Unix(PathBuf),
}

impl Wake {
  fn poke(&self) {
    match self {
      | Self::Tcp(addr) => drop(TcpStream::connect_timeout(addr, Duration::from_millis(500))),
      | Self::Unix(path) => drop(UnixStream::connect(path)),
    }
  }
}

/// 受信口のスレッドごとの停止の合図と、`accept` を起こす相手。
#[derive(Debug, Clone, Default)]
pub struct ListenerCloser {
  stops: Vec<(Sender<()>, Wake)>,
}

impl ListenerCloser {
  pub(super) const fn new(stops: Vec<(Sender<()>, Wake)>) -> Self {
    Self { stops }
  }

  /// 停止をすべて知らせてから、`accept` で待つスレッドを受信口ごとに別のスレッドから起こす（何度呼んでもよい）。
  /// 起こすための接続は受け付けの列が満杯なら待たされうるので、呼び手（ループ・シグナルのスレッド）もほかの
  /// 受信口も待たない。受信口の終了を待つのは `ListenerSet::stop` の停止の期限の中だけ。起こす側のスレッドを
  /// 作れなければ、起こさずに期限で諦める。
  pub fn close(&self) {
    for (stop, _) in &self.stops {
      let _ = stop.send(());
    }
    for (_, wake) in &self.stops {
      let wake = wake.clone();
      let _ = thread::Builder::new().name("worksteal-wake".into()).spawn(move || wake.poke());
    }
  }
}

#[cfg(test)]
mod tests {
  use std::net::{TcpListener, TcpStream};
  use std::sync::mpsc;
  use std::time::{Duration, Instant};

  use super::{ListenerCloser, Wake};

  /// PRRT_kwDOWNkIuc7C_yj4：受け付けの列が満杯で起床の接続が待たされても、`close` は呼び手（ループ・シグナルの
  /// スレッド）を待たせない（終了を待つのは `ListenerSet::stop` の期限の中だけ）。
  #[test]
  fn close_never_waits_for_a_listener_whose_accept_queue_is_full() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let mut queued = Vec::new();
    while queued.len() < 4_096 {
      match TcpStream::connect_timeout(&addr, Duration::from_millis(200)) {
        | Ok(stream) => queued.push(stream),
        | Err(_) => break,
      }
    }
    let (stop, _stopped) = mpsc::channel();
    let closer = ListenerCloser::new(vec![(stop.clone(), Wake::Tcp(addr)), (stop, Wake::Tcp(addr))]);
    let started = Instant::now();
    closer.close();
    let took = started.elapsed();
    drop((queued, listener));
    assert!(took < Duration::from_millis(200), "close returned after {took:?}");
  }
}
