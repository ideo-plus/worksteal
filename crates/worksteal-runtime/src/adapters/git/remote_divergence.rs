//! 同名のリモート追跡ブランチと HEAD の、両方向のコミット数。

/// `refs/remotes/origin/<branch>` と HEAD の差（同じ参照に対して両方向を数える）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RemoteDivergence {
  /// HEAD にだけあるコミットの数（`<ref>..HEAD`）。
  pub local_only: u64,
  /// リモートにだけあるコミットの数（`HEAD..<ref>`）。
  pub remote_only: u64,
}
