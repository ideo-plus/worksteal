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
  /// SQLite の配送行に残した最新の結果。試行予約だけでは書き換えない。
  pub last_error: Option<String>,
}

impl OutboxRecord {
  pub(crate) const PREPARING: &'static str = "PreparingLaunch";
  pub(crate) const SEND_MARKER: &'static str = "OrcaSendMayHaveStarted";
  pub(crate) const START_UNCONFIRMED: &'static str = "OrcaStartUnconfirmed";

  pub(crate) const DIRECT_GATE: &'static str = "GateRecordPendingDirect";
  pub(crate) const LOCATED_GATE: &'static str = "GateRecordPendingLocated";
  pub(crate) const EXITED_DIRECT: &'static str = "OrcaRunExitedDirect";
  pub(crate) const STOP_UNKNOWN: &'static str = "StopUnknown";
  pub(crate) const STOP_SEND_MARKER: &'static str = "OrcaStopMayHaveBeenSent";
  pub(crate) const LOCATED_STOP_SEND_MARKER: &'static str = "LocatedStopMayHaveBeenSent";
  pub(crate) const LOCATED_STOP_PENDING: &'static str = "LocatedStopPending";

  /// 起動の応答が不明で印の照合を待っている。
  pub fn start_unconfirmed(&self) -> bool {
    matches!(self.last_error.as_deref(), Some(Self::START_UNCONFIRMED | Self::SEND_MARKER))
  }

  /// `worker-stop` が `stop_unknown` を返し、`worker-show` による終了確認監視中である。
  pub fn stop_unknown(&self) -> bool {
    matches!(self.payload, OutboxPayload::Interrupt(_)) && self.last_error.as_deref() == Some(Self::STOP_UNKNOWN)
  }

  /// 既知 dispatch への `worker-stop` 送信開始マーカーが付いたまま未完了か。
  pub fn stop_send_in_flight(&self) -> bool {
    matches!(self.payload, OutboxPayload::Interrupt(ref order) if order.dispatch.is_some())
      && matches!(self.last_error.as_deref(), Some(Self::STOP_SEND_MARKER | Self::LOCATED_STOP_SEND_MARKER))
  }

  pub(crate) fn direct_gate(&self) -> bool {
    matches!(self.last_error.as_deref(), Some(Self::DIRECT_GATE | Self::EXITED_DIRECT))
  }

  pub(crate) fn gate_pending(&self) -> bool {
    self.direct_gate()
      || matches!(self.last_error.as_deref(), Some(Self::LOCATED_GATE | "GateRecordStartFailed" | "OrcaRunExited"))
  }

  /// 確定直後（`Pending`・配送 0 回）の行を作る。
  pub fn pending(key: IdempotencyKey, repo: RepoId, payload: OutboxPayload) -> Self {
    let (task, epoch) = match &payload {
      | OutboxPayload::Launch(order) => (Some(order.launch.task.clone()), Some(order.launch.epoch)),
      | OutboxPayload::Interrupt(order) => (Some(order.task.clone()), Some(order.stale_epoch)),
      | OutboxPayload::Notice(message) => (notice_task(message), None),
    };
    Self { key, repo, task, epoch, payload, status: OutboxStatus::Pending, attempts: 0, last_error: None }
  }

  /// 遷移を適用した写しを返す。
  pub fn advanced(&self, transition: &OutboxTransition) -> Self {
    let mut next = self.clone();
    if let Some(code) = &transition.last_error {
      next.last_error = Some(code.clone());
    }
    if let (OutboxPayload::Interrupt(order), Some(dispatch)) = (&mut next.payload, &transition.located_dispatch) {
      order.dispatch = Some(dispatch.clone());
    }
    next.status = transition.status;
    next.attempts = transition.attempts;
    next
  }

  /// 起動命令か。
  pub const fn is_launch(&self) -> bool {
    matches!(self.payload, OutboxPayload::Launch(_))
  }

  /// 担当 Orca Bot への連絡か（`DeadLetter` の通知を連鎖させない判定に使う）。
  pub const fn is_notice(&self) -> bool {
    matches!(self.payload, OutboxPayload::Notice(_))
  }

  /// 元の作業ツリーを開示する通知の行か（SC-018）。
  pub const fn discloses_worktree(&self) -> bool {
    matches!(&self.payload, OutboxPayload::Notice(message) if message.body.disclosure().is_some())
  }
}

fn notice_task(message: &crate::LieutenantMessage) -> Option<TaskUlid> {
  match &message.body {
    | crate::LieutenantNotice::Escalated { task, .. }
    | crate::LieutenantNotice::StopUnconfirmed { task, .. }
    | crate::LieutenantNotice::StopRetryPending { task, .. }
    | crate::LieutenantNotice::Handover { task, .. }
    | crate::LieutenantNotice::SnapshotUnavailable { task, .. } => Some(task.clone()),
    | crate::LieutenantNotice::DeliveryAbandoned { task, .. } | crate::LieutenantNotice::LookupHeld { task, .. } => {
      task.clone()
    },
    | crate::LieutenantNotice::ReloadFailed { .. } => None,
  }
}
