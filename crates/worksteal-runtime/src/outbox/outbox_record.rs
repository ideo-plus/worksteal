//! Outbox の 1 行（メモリ上の写し）。

use worksteal_domain::FencingEpoch;

use super::{OutboxPayload, OutboxStatus, OutboxTransition};
use crate::{IdempotencyKey, RepoId, TaskUlid};

/// `outbox_entries` の 1 行。配送内容は型のまま持ち、永続化では JSON にする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRecord {
  /// 冪等キー（主キー）。
  pub key: IdempotencyKey,
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// 対象タスク（設定の再読込失敗の通知などはなし）。
  pub task: Option<TaskUlid>,
  /// 起動・中断の世代。
  pub epoch: Option<FencingEpoch>,
  /// 配送内容。
  pub payload: OutboxPayload,
  /// 配送状態。
  pub status: OutboxStatus,
  /// これまでの配送回数。
  pub attempts: u32,
  /// worker-start の応答を失い、新規起動の前に印の照合だけを行う。
  pub start_unconfirmed: bool,
}

impl OutboxRecord {
  pub(crate) const START_UNCONFIRMED: &'static str = "OrcaStartUnconfirmed";

  /// 確定直後（`Pending`・配送 0 回）の行を作る。
  pub fn pending(key: IdempotencyKey, repo: RepoId, payload: OutboxPayload) -> Self {
    let (task, epoch) = match &payload {
      | OutboxPayload::Launch(order) => (Some(order.launch.task.clone()), Some(order.launch.epoch)),
      | OutboxPayload::Interrupt(order) => (Some(order.task.clone()), Some(order.stale_epoch)),
      | OutboxPayload::Notice(message) => (notice_task(message), None),
    };
    Self { key, repo, task, epoch, payload, status: OutboxStatus::Pending, attempts: 0, start_unconfirmed: false }
  }

  /// 遷移を適用した写しを返す。
  pub fn advanced(&self, transition: &OutboxTransition) -> Self {
    let mut next = self.clone();
    if let Some(code) = &transition.last_error {
      next.start_unconfirmed = code == Self::START_UNCONFIRMED;
    }
    next.status = transition.status;
    next.attempts = transition.attempts;
    next
  }

  /// 起動命令か。
  pub const fn is_launch(&self) -> bool {
    matches!(self.payload, OutboxPayload::Launch(_))
  }

  /// 担当中将への連絡か（`DeadLetter` の通知を連鎖させない判定に使う）。
  pub const fn is_notice(&self) -> bool {
    matches!(self.payload, OutboxPayload::Notice(_))
  }
}

fn notice_task(message: &crate::LieutenantMessage) -> Option<TaskUlid> {
  match &message.body {
    | crate::LieutenantNotice::Escalated { task, .. }
    | crate::LieutenantNotice::Handover { task, .. }
    | crate::LieutenantNotice::SnapshotUnavailable { task, .. } => Some(task.clone()),
    | crate::LieutenantNotice::DeliveryAbandoned { task, .. } => task.clone(),
    | crate::LieutenantNotice::ReloadFailed { .. } => None,
  }
}
