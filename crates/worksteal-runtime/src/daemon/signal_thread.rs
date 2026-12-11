//! シグナルを受ける専用スレッド（`SIGHUP` は再読込、`SIGTERM`・`SIGINT` は停止としてループへ送る）。

use std::io;
use std::sync::mpsc::SyncSender;
use std::thread::{self, JoinHandle};

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::{Handle, Signals};

use super::LoopMessage;

/// 起動したシグナルのスレッド。`stop` で登録を外して回収する。
#[derive(Debug)]
pub struct SignalThread {
  handle: Handle,
  join: JoinHandle<()>,
}

impl SignalThread {
  /// 登録してスレッドを起動する。
  pub fn spawn(inbox: SyncSender<LoopMessage>) -> io::Result<Self> {
    let mut signals = Signals::new([SIGHUP, SIGTERM, SIGINT])?;
    let handle = signals.handle();
    let join = thread::Builder::new().name("worksteal-signals".into()).spawn(move || {
      for signal in signals.forever() {
        let message = if signal == SIGHUP { LoopMessage::Reload } else { LoopMessage::Shutdown };
        if inbox.send(message).is_err() {
          return;
        }
      }
    })?;
    Ok(Self { handle, join })
  }

  /// 登録を外してスレッドを回収する。
  pub fn stop(self) {
    self.handle.close();
    let _ = self.join.join();
  }
}
