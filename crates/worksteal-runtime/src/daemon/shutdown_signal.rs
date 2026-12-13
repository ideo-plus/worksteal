//! シグナルのスレッドとループが共有する印（RR46-010）。受け口が詰まっていても、ループは原子的な読み取り
//! 1 回で停止の要求とその期限、保留中の再読込を知る。停止の要求を受けた時点で受信口の新規受付も閉じる。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use super::{ListenerCloser, ShutdownPlan};

/// 最初に受けた停止の要求の期限・保留中の再読込・停止のときに閉じる受信口。書き手は待たない。
#[derive(Debug, Clone, Default)]
pub struct ShutdownSignal {
  plan: Arc<OnceLock<ShutdownPlan>>,
  reload: Arc<AtomicBool>,
  closer: Arc<OnceLock<ListenerCloser>>,
}

impl ShutdownSignal {
  /// まだ立っていない印。
  pub fn new() -> Self {
    Self::default()
  }

  /// 停止を要求する。2 回目以降は最初の期限を保ち、それを返す。受信口が登録済みなら、ループを待たずに閉じる。
  pub fn raise(&self, plan: ShutdownPlan) -> ShutdownPlan {
    let plan = *self.plan.get_or_init(|| plan);
    if let Some(closer) = self.closer.get() {
      closer.close();
    }
    plan
  }

  /// 受けた停止の要求の期限（なければ `None`）。
  pub fn plan(&self) -> Option<ShutdownPlan> {
    self.plan.get().copied()
  }

  /// 停止の要求で閉じる受信口を登録する（最初の 1 つだけ）。登録より先に停止の要求を受けていれば、すぐ閉じる。
  pub fn attach_closer(&self, closer: ListenerCloser) {
    let _ = self.closer.set(closer);
    if let (Some(_), Some(closer)) = (self.plan.get(), self.closer.get()) {
      closer.close();
    }
  }

  /// 再読込を保留する（待たない。何度呼んでも 1 回分にまとまる）。
  pub fn request_reload(&self) {
    self.reload.store(true, Ordering::SeqCst);
  }

  pub(super) fn reload_pending(&self) -> bool {
    self.reload.load(Ordering::SeqCst)
  }

  /// 保留中の再読込を取り出す（あれば `true` を返し、保留を消す）。
  pub fn take_reload(&self) -> bool {
    self.reload.swap(false, Ordering::SeqCst)
  }
}
