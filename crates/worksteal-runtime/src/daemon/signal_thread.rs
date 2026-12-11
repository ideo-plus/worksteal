//! シグナルを受ける専用スレッド（`SIGHUP` は再読込、`SIGTERM` は停止としてループへ送る）。
//!
//! `SIGINT` は `daemon.mode: foreground`（端末の Ctrl-C）のときだけ停止にする。`launchd` 配下では受けたことを
//! ログに出すだけで止まらない（設計書 §4.5。登録を外すと既定の動作でプロセスが即死し、停止の順序を踏めない）。

use std::io;
use std::sync::mpsc::{SyncSender, TrySendError};
use std::thread::{self, JoinHandle};

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::{Handle, Signals};

use super::{LoopMessage, ShutdownPlan, ShutdownSignal};
use crate::DaemonMode;

/// 起動したシグナルのスレッド。`stop` で登録を外して回収する。
#[derive(Debug)]
pub struct SignalThread {
  handle: Handle,
  join: JoinHandle<()>,
}

impl SignalThread {
  /// 登録してスレッドを起動する。停止の期限（`ShutdownPlan`）はシグナルを受けた時刻から数える。停止のシグナルは
  /// まず共有の印（`shutdown`）を立て、受け口が満杯でもループが即座に気づけるようにする（RR46-010）。
  pub fn spawn(inbox: SyncSender<LoopMessage>, mode: DaemonMode, shutdown: ShutdownSignal) -> io::Result<Self> {
    let mut signals = Signals::new([SIGHUP, SIGTERM, SIGINT])?;
    let handle = signals.handle();
    let join = thread::Builder::new().name("worksteal-signals".into()).spawn(move || {
      for signal in signals.forever() {
        let (name, message) = match signal {
          | SIGHUP => ("SIGHUP", Some(LoopMessage::Reload)),
          | SIGINT if mode == DaemonMode::Launchd => ("SIGINT", None),
          | SIGINT => ("SIGINT", Some(LoopMessage::Shutdown(shutdown.raise(ShutdownPlan::start())))),
          | _ => ("SIGTERM", Some(LoopMessage::Shutdown(shutdown.raise(ShutdownPlan::start())))),
        };
        let _ = inbox.try_send(LoopMessage::SignalReceived(name));
        let gone = match message {
          | Some(stop @ LoopMessage::Shutdown(_)) => matches!(inbox.try_send(stop), Err(TrySendError::Disconnected(_))),
          | Some(other) => inbox.send(other).is_err(),
          | None => false,
        };
        if gone {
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
