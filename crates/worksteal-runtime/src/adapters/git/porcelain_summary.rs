//! `git status --porcelain=v2 --branch` の要約。

/// `git status --porcelain=v2 --branch` の要約。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PorcelainSummary {
  /// 現在のブランチ名。detached HEAD なら `None`。
  pub branch: Option<String>,
  /// 設定された upstream（`# branch.upstream`）。未設定なら `None`。
  pub upstream: Option<String>,
  /// 変更行（`1`・`2`・`u`）の数。staged・unstaged・未解決の衝突を含む。
  pub tracked_changes: usize,
  /// untracked の行（`?`）の数。ignored は含まない。
  pub untracked: usize,
}

impl PorcelainSummary {
  /// detached HEAD か。
  pub const fn is_detached(&self) -> bool {
    self.branch.is_none()
  }
}
