//! Outbox 1 行の配送内容。

use super::{InterruptOrder, LaunchOrder};
use crate::LieutenantMessage;

/// ドライバが 1 回の配送として実行する内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutboxPayload {
  /// 作業ツリーの準備 → push 防護 → 起動 →（ゲート対象なら）起動記録。
  Launch(LaunchOrder),
  /// 旧担当の停止。
  Interrupt(InterruptOrder),
  /// 担当 Orca Bot への連絡。
  Notice(LieutenantMessage),
}

impl OutboxPayload {
  /// `outbox_entries.effect_type` の値。
  pub const fn effect_type(&self) -> &'static str {
    match self {
      | Self::Launch(order) if order.launch.resume => "ResumeWorker",
      | Self::Launch(_) => "SpawnWorker",
      | Self::Interrupt(_) => "InterruptWorker",
      | Self::Notice(_) => "NotifyLieutenant",
    }
  }
}
