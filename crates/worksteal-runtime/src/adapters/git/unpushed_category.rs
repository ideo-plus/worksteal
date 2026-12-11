//! 未 push 差分の 6 類型（SRS REQ-WS-023）と作業ツリー状態の分類。

use worksteal_domain::WorktreeState;

use super::WorktreeFacts;

/// 未 push 差分の類型。1 つでも当たれば `NoPrWithUnpushedLocalDiff` になる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnpushedCategory {
  /// U1：未コミット変更（staged・unstaged・未解決の衝突）。
  UncommittedChanges,
  /// U2：どのリモートからも辿れないコミット。
  UnpushedCommits,
  /// U3：untracked ファイル（ignored は含まない）。
  Untracked,
  /// U4：detached HEAD。
  DetachedHead,
  /// U5：この作業ツリーに帰属する stash。
  Stash,
  /// U6：リモートとローカルの両方にだけあるコミットがある（diverged）。
  Diverged,
}

impl UnpushedCategory {
  /// 6 類型すべて。
  pub const ALL: [Self; 6] =
    [Self::UncommittedChanges, Self::UnpushedCommits, Self::Untracked, Self::DetachedHead, Self::Stash, Self::Diverged];

  /// この類型が当たるか。
  pub fn holds(self, facts: &WorktreeFacts) -> bool {
    match self {
      | Self::UncommittedChanges => facts.status.tracked_changes > 0,
      | Self::UnpushedCommits => facts.unpushed_commits > 0,
      | Self::Untracked => facts.status.untracked > 0,
      | Self::DetachedHead => facts.status.is_detached(),
      | Self::Stash => facts.attributed_stashes > 0,
      | Self::Diverged => facts.remote_only_commits.is_some_and(|n| n > 0) && facts.unpushed_commits > 0,
    }
  }

  /// 当たる類型をすべて返す。
  pub fn detect(facts: &WorktreeFacts) -> Vec<Self> {
    Self::ALL.into_iter().filter(|category| category.holds(facts)).collect()
  }

  /// PR が無い前提で作業ツリーの状態を決める。類型が 1 つでも当たれば未 push、
  /// どれも当たらなければ自分の名前のリモートブランチの有無で push 済みかクリーンかを決める。
  pub fn classify(facts: &WorktreeFacts) -> WorktreeState {
    if !Self::detect(facts).is_empty() {
      WorktreeState::NoPrWithUnpushedLocalDiff
    } else if facts.remote_only_commits.is_some() {
      WorktreeState::NoPrWithPushedBranch
    } else {
      WorktreeState::NoPrClean
    }
  }
}

#[cfg(test)]
mod tests {
  use worksteal_domain::WorktreeState;

  use super::UnpushedCategory;
  use crate::adapters::git::{PorcelainSummary, WorktreeFacts};

  fn clean() -> WorktreeFacts {
    WorktreeFacts {
      status: PorcelainSummary { branch: Some("b".to_string()), ..PorcelainSummary::default() },
      ..WorktreeFacts::default()
    }
  }

  #[test]
  fn each_category_is_detected_and_means_unpushed() {
    type Case = (UnpushedCategory, fn(&mut WorktreeFacts));
    let cases: [Case; 6] = [
      (UnpushedCategory::UncommittedChanges, |f| f.status.tracked_changes = 1),
      (UnpushedCategory::UnpushedCommits, |f| f.unpushed_commits = 1),
      (UnpushedCategory::Untracked, |f| f.status.untracked = 1),
      (UnpushedCategory::DetachedHead, |f| f.status.branch = None),
      (UnpushedCategory::Stash, |f| f.attributed_stashes = 1),
      (UnpushedCategory::Diverged, |f| {
        f.unpushed_commits = 1;
        f.remote_only_commits = Some(1);
      }),
    ];
    for (category, apply) in cases {
      let mut facts = clean();
      apply(&mut facts);
      assert!(UnpushedCategory::detect(&facts).contains(&category), "{category:?}");
      assert_eq!(UnpushedCategory::classify(&facts), WorktreeState::NoPrWithUnpushedLocalDiff, "{category:?}");
    }
  }

  #[test]
  fn without_categories_the_remote_branch_decides() {
    assert_eq!(UnpushedCategory::classify(&clean()), WorktreeState::NoPrClean);
    let pushed = WorktreeFacts { remote_only_commits: Some(0), ..clean() };
    assert_eq!(UnpushedCategory::classify(&pushed), WorktreeState::NoPrWithPushedBranch);
    let behind = WorktreeFacts { remote_only_commits: Some(2), ..clean() };
    assert_eq!(UnpushedCategory::classify(&behind), WorktreeState::NoPrWithPushedBranch);
  }
}
