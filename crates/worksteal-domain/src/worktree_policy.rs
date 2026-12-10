//! 未 push ローカル差分残存時の引き継ぎポリシー。

/// 未 push 差分残存時の取り扱いポリシー。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreePolicy {
  /// 安全条件 4 件すべて充足時のみ既存 worktree を引き継ぎ、それ以外は `Escalated` とする。
  HandoverOrEscalate,
  /// 未 push 差分がある場合は常に差分保全のまま `Escalated` とする。
  EscalateOnly,
}
