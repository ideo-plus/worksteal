//! GitHub 上で観測された PR / Merge Queue の状態。

use crate::EjectionReason;

/// 単調比較可能な GitHub 観測状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedGitHubState {
  /// 通常のオープン状態（または PR 未作成の Issue 同期）。
  Open,
  /// GitHub Merge Queue に投入済み。
  InMergeQueue,
  /// PR がマージ済み。
  Merged,
  /// GitHub Merge Queue から脱落・エラー終了した。
  Ejected(EjectionReason),
}

impl ObservedGitHubState {
  /// 同一秒衝突時の進行方向順位（`Open < InMergeQueue < Merged`）を返す。
  pub const fn monotonic_rank(self) -> u8 {
    match self {
      | Self::Open => 0,
      | Self::InMergeQueue => 1,
      | Self::Merged => 2,
      | Self::Ejected(_) => 1,
    }
  }
}
