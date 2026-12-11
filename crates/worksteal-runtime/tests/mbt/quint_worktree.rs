//! Quint の `WorktreeState`。

/// 作業ツリーの 4 状態（PR 番号はタスクの `pr_number` から補う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuintWorktree {
  /// `WtPrExists`。
  PrExists,
  /// `WtNoPrPushed`。
  NoPrPushed,
  /// `WtNoPrUnpushedDiff`。
  NoPrUnpushedDiff,
  /// `WtNoPrClean`。
  NoPrClean,
}

impl QuintWorktree {
  /// 列挙子名から。
  pub fn parse(tag: &str) -> Result<Self, String> {
    Ok(match tag {
      | "WtPrExists" => Self::PrExists,
      | "WtNoPrPushed" => Self::NoPrPushed,
      | "WtNoPrUnpushedDiff" => Self::NoPrUnpushedDiff,
      | "WtNoPrClean" => Self::NoPrClean,
      | other => return Err(format!("unknown WorktreeState {other}")),
    })
  }
}
