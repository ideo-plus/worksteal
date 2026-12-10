//! 状態遷移によって確定した純粋ドメインイベント。

use crate::{
  AttemptCount, EjectionReason, EscalationReason, FencingEpoch, PrNumber, PriorityTier, TaskKey, TaskState,
  TimestampSecs, WorkerKey,
};

/// 状態遷移の事実を記録するドメインイベント。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainEvent {
  /// 新規タスクが登録された。
  TaskEnqueued {
    /// 登録されたタスクキー。
    task_key: TaskKey,
    /// 初期状態（`Queued` または `Blocked`）。
    initial_state: TaskState,
  },
  /// タスク状態が遷移した。
  TaskStateChanged {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 遷移前状態。
    from: TaskState,
    /// 遷移後状態。
    to: TaskState,
  },
  /// タスクがワーカーへ割り当てられた（またはスティールされた）。
  TaskAssigned {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 担当ワーカーキー。
    worker_key: WorkerKey,
    /// 発行されたフェンシング世代番号。
    epoch: FencingEpoch,
  },
  /// 関連 PR がタスクへ紐付けられた。
  PrLinked {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 紐付けられた PR 番号。
    pr_number: PrNumber,
  },
  /// PR が Merge Queue から脱落した。
  MergeQueueEjected {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 対象 PR 番号。
    pr_number: PrNumber,
    /// 脱落理由。
    reason: EjectionReason,
    /// 加算後の連続失敗回数。
    attempts: AttemptCount,
  },
  /// 複合ハートビートによりリースが延長された。
  LeaseExtended {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 担当ワーカーキー。
    worker_key: WorkerKey,
    /// 更新後の活動時刻。
    effective_activity_at: TimestampSecs,
  },
  /// `Idle`/`Completed` 放置検知により猶予期限が設定された。
  GraceDeadlineArmed {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 担当ワーカーキー。
    worker_key: WorkerKey,
    /// 設定された猶予期限。
    deadline: TimestampSecs,
  },
  /// ワーカーが `Faulted` と判定された。
  WorkerFaulted {
    /// 異常停止したワーカーキー。
    worker_key: WorkerKey,
    /// 解放対象タスクキー。
    task_key: TaskKey,
  },
  /// タスク優先度が更新または昇格された。
  TaskPriorityUpdated {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 更新後の優先度。
    priority: PriorityTier,
  },
  /// タスクの一時除外フラグが変更された。
  TaskExclusionChanged {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 変更後の除外有無。
    excluded: bool,
  },
  /// タスクが `Escalated` へ遷移した、または閉じ漏れ警告が発行された。
  TaskEscalated {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 原因種別。
    reason: EscalationReason,
  },
  /// リポジトリプールの一時停止状態が変更された。
  PoolPauseChanged {
    /// 変更後の一時停止フラグ。
    paused: bool,
  },
  /// 古いまたは重複する GitHub 観測が無害に無視された。
  ObservationIgnored {
    /// 対象タスクキー（特定できた場合）。
    task_key: Option<TaskKey>,
  },
}
