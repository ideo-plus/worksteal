//! シグナルのスレッドとループが共有する停止の印（RR46-010）。受け口が詰まっていても、ループは原子的な読み取り
//! 1 回で停止の要求とその期限を知る。

use std::sync::{Arc, OnceLock};

use super::ShutdownPlan;

/// 最初に受けた停止の要求の期限。書くのは一度だけで、読み取りは待たない。
#[derive(Debug, Clone, Default)]
pub struct ShutdownSignal {
  plan: Arc<OnceLock<ShutdownPlan>>,
}

impl ShutdownSignal {
  /// まだ立っていない印。
  pub fn new() -> Self {
    Self::default()
  }

  /// 停止を要求する。2 回目以降は最初の期限を保ち、それを返す。
  pub fn raise(&self, plan: ShutdownPlan) -> ShutdownPlan {
    *self.plan.get_or_init(|| plan)
  }

  /// 受けた停止の要求の期限（なければ `None`）。
  pub fn plan(&self) -> Option<ShutdownPlan> {
    self.plan.get().copied()
  }
}
