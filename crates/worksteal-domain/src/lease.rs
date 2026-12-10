//! タスクとワーカー間の排他リースおよび活動時刻情報。

use crate::{FencingEpoch, TaskKey, TimestampSecs, WorkerKey};

/// 割当済みタスクに紐付く有効リース。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease {
  /// 担当ワーカーキー。
  pub worker_key: WorkerKey,
  /// 対象タスクキー。
  pub task_key: TaskKey,
  /// この割当に対して発行された単調増加フェンシング世代番号。
  pub epoch: FencingEpoch,
  /// 複合ハートビートにより前進更新される最終有効活動時刻。
  pub effective_activity_at: TimestampSecs,
  /// `Idle`/`Completed` 放置検知時に設定される猶予期限。
  pub grace_deadline: Option<TimestampSecs>,
}

impl Lease {
  /// 新規割当・スティーリング確定時のリースを生成する。
  pub const fn new(worker_key: WorkerKey, task_key: TaskKey, epoch: FencingEpoch, now: TimestampSecs) -> Self {
    Self { worker_key, task_key, epoch, effective_activity_at: now, grace_deadline: None }
  }
}
