//! 子作業ツリーの起点。

use worksteal_domain::PrNumber;

/// 子作業ツリーをどこから作るか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeBase {
  /// 既存 PR の head から。
  Pr(PrNumber),
  /// push 済みのブランチから。
  PushedBranch(String),
  /// 既定ブランチから。
  DefaultBranch,
}
