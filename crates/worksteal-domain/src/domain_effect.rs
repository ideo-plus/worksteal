//! Functional Core が Imperative Shell へ要求する純粋データ副作用。

use alloc::vec::Vec;

use crate::{EscalationReason, FencingEpoch, IssueNumber, PrNumber, TaskKey, WorkerKey};

/// 状態遷移の結果として外部アダプタが実行すべき副作用要求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainEffect {
  /// 新規または空きワーカーへタスクを割り当てて起動する。
  SpawnWorker {
    /// 割当先ワーカーキー。
    worker_key: WorkerKey,
    /// 割当対象タスクキー。
    task_key: TaskKey,
    /// 発行された単調増加フェンシング世代番号。
    epoch: FencingEpoch,
  },
  /// 既存タスクのリカバリ・スティーリングでワーカーへ再開指示を出す。
  ResumeWorker {
    /// 引き継ぎ先ワーカーキー。
    worker_key: WorkerKey,
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 新たに発行された単調増加フェンシング世代番号。
    epoch: FencingEpoch,
  },
  /// 失効またはスティールされた旧ワーカーへ中断・停止指示を送る。
  InterruptWorker {
    /// 中断対象の旧ワーカーキー。
    worker_key: WorkerKey,
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 無効化された旧フェンシング世代番号。
    stale_epoch: FencingEpoch,
  },
  /// `Escalated` 遷移または PR マージ後 Issue 閉じ漏れを担当 Orca Bot へ通知する。
  NotifyLieutenant {
    /// 対象タスクキー。
    task_key: TaskKey,
    /// 関連 PR 番号（存在する場合）。
    pr_number: Option<PrNumber>,
    /// エスカレーションまたは通知の原因。
    reason: EscalationReason,
    /// 未クローズのまま残存している Issue 一覧（閉じ漏れ通知時）。
    unclosed_issues: Vec<IssueNumber>,
  },
}

impl DomainEffect {
  /// `Option::clone` の未解釈公理に依存せず明示的ループで複製する。
  pub fn duplicate(&self) -> Self {
    match self {
      | Self::SpawnWorker { worker_key, task_key, epoch } => {
        Self::SpawnWorker { worker_key: *worker_key, task_key: *task_key, epoch: *epoch }
      },
      | Self::ResumeWorker { worker_key, task_key, epoch } => {
        Self::ResumeWorker { worker_key: *worker_key, task_key: *task_key, epoch: *epoch }
      },
      | Self::InterruptWorker { worker_key, task_key, stale_epoch } => {
        Self::InterruptWorker { worker_key: *worker_key, task_key: *task_key, stale_epoch: *stale_epoch }
      },
      | Self::NotifyLieutenant { task_key, pr_number, reason, unclosed_issues } => {
        let mut copied: Vec<IssueNumber> = Vec::new();
        let mut i: usize = 0;
        while i < unclosed_issues.len() {
          copied.push(unclosed_issues[i]);
          i += 1;
        }
        Self::NotifyLieutenant { task_key: *task_key, pr_number: *pr_number, reason: *reason, unclosed_issues: copied }
      },
    }
  }
}
