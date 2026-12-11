//! 作業ツリーの検査で集めた事実（分類の入力）。

use super::{PorcelainSummary, RemoteDivergence};

/// 作業ツリーの検査で集めた事実。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorktreeFacts {
  /// `status --porcelain=v2` の要約。
  pub status: PorcelainSummary,
  /// どのリモート追跡ブランチからも辿れないコミットの数（N12）。
  pub unpushed_commits: u64,
  /// この作業ツリーに帰属する stash の数（N4）。
  pub attributed_stashes: usize,
  /// 自分の名前のリモート追跡ブランチがあれば、それと HEAD の両方向の差。無ければ `None`。
  pub same_name_remote: Option<RemoteDivergence>,
}
