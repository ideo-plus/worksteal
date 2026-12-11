//! 旧担当ワーカーへの中断命令。

use worksteal_domain::FencingEpoch;

use crate::{DispatchId, TaskUlid, WorkerId};

/// 失効した世代で動くワーカーを止める命令。dispatch が分からなければ止める相手はいない（未起動）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptOrder {
  /// 旧担当ワーカー。
  pub worker: WorkerId,
  /// 旧担当の dispatch（起動を確認できていなければ `None`）。
  pub dispatch: Option<DispatchId>,
  /// 対象タスク。
  pub task: TaskUlid,
  /// 失効した世代。
  pub stale_epoch: FencingEpoch,
}
