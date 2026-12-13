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
  /// 宛先の Orca Bot 名。
  pub target_bot: String,
  /// 本文。
  pub body: LieutenantNotice,
}
