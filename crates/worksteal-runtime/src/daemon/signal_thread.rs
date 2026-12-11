//! シグナルを受ける専用スレッド（`SIGHUP` は再読込、`SIGTERM` は停止としてループへ送る）。
//!
//! `SIGINT` は `daemon.mode: foreground`（端末の Ctrl-C）のときだけ停止にする。`launchd` 配下では受けたことを
//! ログに出すだけで止まらない（設計書 §4.5。登録を外すと既定の動作でプロセスが即死し、停止の順序を踏めない）。

use std::io;
use std::sync::mpsc::SyncSender;
use std::thread::{self, JoinHandle};

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::{Handle, Signals};

use super::{LoopMessage, ShutdownPlan};
use crate::DaemonMode;

/// 起動したシグナルのスレッド。`stop` で登録を外して回収する。
#[derive(Debug)]
pub struct SignalThread {
  handle: Handle,
  join: JoinHandle<()>,
}

impl SignalThread {
  /// 登録してスレッドを起動する。停止の期限（`ShutdownPlan`）はシグナルを受けた時刻から数える。
  pub fn spawn(inbox: SyncSender<LoopMessage>, mode: DaemonMode) -> io::Result<Self> {
    let mut signals = Signals::new([SIGHUP, SIGTERM, SIGINT])?;
    let handle = signals.handle();
    let join = thread::Builder::new().name("worksteal-signals".into()).spawn(move || {
      for signal in signals.forever() {
        let (name, message) = match signal {
          | SIGHUP => ("SIGHUP", Some(LoopMessage::Reload)),
          | SIGINT if mode == DaemonMode::Launchd => ("SIGINT", None),
          | SIGINT => ("SIGINT", Some(LoopMessage::Shutdown(ShutdownPlan::start()))),
          | _ => ("SIGTERM", Some(LoopMessage::Shutdown(ShutdownPlan::start()))),
        };
        let _ = inbox.try_send(LoopMessage::SignalReceived(name));
        if let Some(message) = message
          && inbox.send(message).is_err()
        {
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
