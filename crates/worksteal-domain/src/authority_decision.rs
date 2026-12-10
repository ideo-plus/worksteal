//! 権限境界判定器の判定結果。

use crate::RestrictedAction;

/// 要求操作に対する自動実行可否の判定結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityDecision {
  /// 自動実行を許可する。
  Permitted,
  /// 自動実行を拒否し、指定の禁止領域理由で無条件 `Escalated` とする。
  Escalate(RestrictedAction),
}
