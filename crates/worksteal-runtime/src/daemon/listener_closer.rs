//! 受信口へ停止を知らせる口。ループは停止の要求を受けた時点でこれを呼び、新規の受付を先に閉じる（REV46-004）。

use std::net::{SocketAddr, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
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

  /// 停止を知らせ、`accept` で待つスレッドを起こす（何度呼んでもよい）。
  pub fn close(&self) {
    for (stop, wake) in &self.stops {
      let _ = stop.send(());
      wake.poke();
    }
  }
}
