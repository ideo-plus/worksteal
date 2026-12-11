//! ワーカーに渡す作業ツリー。

use super::{ChildWorktreePlan, WorktreePath};

/// ワーカーに渡す作業ツリー（核が作業ツリーの引き継ぎ判定の結果を写したもの）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeAssignment {
  /// 既存の作業ツリーを引き継ぐ。
  Existing(WorktreePath),
  /// 子作業ツリーを新しく作る。
  NewChild(ChildWorktreePlan),
}
