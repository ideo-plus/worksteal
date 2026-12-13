//! 担当 Orca Bot へエスカレーション・通知する原因分類。

use crate::{AttemptCount, RestrictedAction};

/// `Escalated` 遷移または閉じ漏れ警告の原因サマリ種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscalationReason {
  /// 連続失敗・スティール回数がポイズンピル上限に到達した。
  PoisonPill {
    /// 上限に到達した連続失敗・スティール回数。
    attempts: AttemptCount,
  },
  /// 禁止操作 5 領域のいずれかが要求された。
  RestrictedAction(RestrictedAction),
  /// 未 push 差分残存かつ引き継ぎ安全条件未充足または `EscalateOnly` 設定である。
  UnpushedDiffUnsafe,
  /// PR マージ後の猶予経過後も未クローズの `linked_issues` が残存している。
  UnclosedIssuesAfterMerge,
}
