//! Imperative Shell が外部の判定から持ち込む `Escalated` の原因。

use crate::{EscalationReason, RestrictedAction};

/// `escalate_task` が受け付ける `Escalated` の原因（ポイズンピル・閉じ漏れは Core 内部の判定だけが作る）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalEscalationCause {
  /// 禁止操作 5 領域のいずれかが要求された。
  RestrictedAction(RestrictedAction),
  /// 未 push 差分残存かつ引き継ぎ安全条件未充足または `EscalateOnly` 設定である。
  UnpushedDiffUnsafe,
}

impl ExternalEscalationCause {
  /// 担当 Orca Bot へ通知する原因サマリ種別へ写す。
  pub const fn escalation_reason(self) -> EscalationReason {
    match self {
      | Self::RestrictedAction(action) => EscalationReason::RestrictedAction(action),
      | Self::UnpushedDiffUnsafe => EscalationReason::UnpushedDiffUnsafe,
    }
  }
}
