//! スティーリング時の作業ツリー状態 4 分類。

use crate::PrNumber;

/// 作業ツリー引き継ぎ判定に用いる 4 状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeState {
  /// 対象タスクに対応する既存 PR がリモートに存在する。
  HasExistingPr {
    /// 既存 PR の番号。
    pr_number: PrNumber,
  },
  /// PR 未作成だが、最新変更はリモート作業ブランチへ push 済みである。
  NoPrWithPushedBranch,
  /// PR 未作成かつ未 push のローカル差分（未コミット・untracked・stash・diverged 等）が残存する。
  NoPrWithUnpushedLocalDiff,
  /// PR 未作成かつ未 push 差分が存在しないクリーン状態である。
  NoPrClean,
}
