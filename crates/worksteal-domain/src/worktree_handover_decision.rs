//! 作業ツリー引き継ぎ判定器の純粋判定結果。

use crate::PrNumber;

/// スティーリング時の作業ツリー処理方針。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeHandoverDecision {
  /// 元 worktree に触れず、新規 child worktree へ既存リモート PR ブランチをチェックアウトする。
  NewChildWorktreeFromPr {
    /// チェックアウト対象の PR 番号。
    pr_number: PrNumber,
  },
  /// 新規 child worktree へ push 済みリモート作業ブランチをチェックアウトして続行する。
  NewChildWorktreeFromPushedBranch,
  /// 安全条件 4 件をすべて満たす既存 worktree を引き継ぐ。
  HandoverExistingWorktree,
  /// 既定ベースブランチから新規 child worktree を作成して開始する。
  NewChildWorktreeFromBase,
  /// ローカル差分を保全したまま `Escalated` へ遷移し担当 Orca Bot へ通知する。
  EscalatePreservingDiff,
}
