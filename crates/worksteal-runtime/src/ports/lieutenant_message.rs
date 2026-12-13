//! 担当 Orca Bot への連絡 1 通。

use super::LieutenantNotice;
use crate::{IdempotencyKey, RepoId};

/// 担当 Orca Bot への連絡 1 通。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LieutenantMessage {
  /// 冪等キー（本文の先頭に書き、受け手が重複を除く）。
  pub idempotency_key: IdempotencyKey,
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// 命令作成時に確定した失敗通知経路。
  pub channel: Option<crate::EscalationChannel>,
  /// 宛先の Orca Bot 名。
  pub target_bot: String,
  /// 本文。
  pub body: LieutenantNotice,
}

impl LieutenantMessage {
  pub(crate) fn reports_failed_interrupt(&self) -> bool {
    matches!(self.body, LieutenantNotice::StopUnconfirmed { .. })
      || matches!(&self.body, LieutenantNotice::DeliveryAbandoned { abandoned_key, .. } if abandoned_key.as_str().starts_with("interrupt:"))
  }
}
