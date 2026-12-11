//! シグナルを受ける専用スレッド（`SIGHUP` は再読込の保留、`SIGTERM` は停止としてループへ渡す）。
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
  /// まず共有の印（`shutdown`）を立て、受け口が満杯でもループが即座に気づけるようにする（RR46-010）。印に登録
  /// された受信口はその場で閉じる。`SIGHUP` も印に再読込の保留を立てるだけで、受け口が満杯でも待たない（受け口
  /// へはループを起こすための `SignalReceived` を送れたら送る）。どのシグナルもこのスレッドを塞がない。
  pub fn spawn(inbox: SyncSender<LoopMessage>, mode: DaemonMode, shutdown: ShutdownSignal) -> io::Result<Self> {
    let mut signals = Signals::new([SIGHUP, SIGTERM, SIGINT])?;
    let handle = signals.handle();
    let join = thread::Builder::new().name("worksteal-signals".into()).spawn(move || {
      for signal in signals.forever() {
        let (name, stop) = match signal {
          | SIGHUP => {
            shutdown.request_reload();
            ("SIGHUP", None)
          },
          | SIGINT if mode == DaemonMode::Launchd => ("SIGINT", None),
          | SIGINT => ("SIGINT", Some(shutdown.raise(ShutdownPlan::start()))),
          | _ => ("SIGTERM", Some(shutdown.raise(ShutdownPlan::start()))),
        };
        let _ = inbox.try_send(LoopMessage::SignalReceived(name));
        let gone = stop.is_some_and(|plan| {
          matches!(inbox.try_send(LoopMessage::Shutdown(plan)), Err(TrySendError::Disconnected(_)))
        });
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
