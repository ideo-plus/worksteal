//! 旧担当ワーカーへの中断命令。

use worksteal_domain::FencingEpoch;

use crate::{DispatchId, RepoId, TaskUlid, WorkerId};

/// 失効した世代で動くワーカーを止める命令。dispatch 未記録の場合は元の起動キーで照合する。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptOrder {
  /// 元の起動キーのリポジトリ。
  pub repo: RepoId,
  /// 命令作成時に確定した失敗通知経路。
  pub channel: Option<crate::EscalationChannel>,
  /// 命令確定時の通知先。古い行では欠落する。
  pub target_bot: Option<String>,
  /// 旧担当ワーカー。
  pub worker: WorkerId,
  /// 旧担当の dispatch（起動を確認できていなければ `None`）。
  pub dispatch: Option<DispatchId>,
  /// 旧担当を冪等印で照合する Run。Run を切り替えるときに固定する。
  pub lookup_run: Option<String>,
  /// 対象タスク。
  pub task: TaskUlid,
  /// 失効した世代。
  pub stale_epoch: FencingEpoch,
}
