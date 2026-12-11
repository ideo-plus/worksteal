//! リポジトリ全体で共有される stash を作業ツリーへ帰属させる（未決 N4 の決定を、ブランチ名の変更・作り直しに耐えるよう改めた）。

use std::collections::BTreeSet;

use crate::{PortError, PortErrorKind};

const BRANCH_LINE_PREFIX: &str = "branch refs/heads/";

/// `git stash list --format=%gd%x09%H%x09%gs` の出力から、`branch` の作業ツリーに帰属させる stash を数える。
///
/// 件名が `On <name>: …` か `WIP on <name>: …` で、`<name>` を対象とは別の作業ツリーがチェックアウトしている
/// （`owned_elsewhere` に含まれ `branch` と異なる）ときだけ、その作業ツリーの stash として数えない。
/// ブランチが存在するだけでは持ち主の証拠にならない（改名後に同じ名前を作り直せる）。それ以外（対象のブランチ、
/// 休眠・改名・削除されたブランチ、`(no branch)`、どちらの形でもない件名）は差分を黙殺しないよう対象に数える。
/// タブ区切り 3 欄でない行は `Malformed`。
pub fn attributed_stash_count(
  stash_list: &str,
  branch: Option<&str>,
  owned_elsewhere: &BTreeSet<String>,
) -> Result<usize, PortError> {
  let mut count = 0_usize;
  for line in stash_list.split('\n').filter(|line| !line.is_empty()) {
    let mut fields = line.splitn(3, '\t');
    let (Some(selector), Some(_), Some(subject)) = (fields.next(), fields.next(), fields.next()) else {
      return Err(PortError::new(PortErrorKind::Malformed, "git stash list: expected three tab-separated fields"));
    };
    if !selector.starts_with("stash@{") {
      return Err(PortError::new(PortErrorKind::Malformed, "git stash list: unexpected selector"));
    }
    let owner = subject.strip_prefix("WIP on ").or_else(|| subject.strip_prefix("On ")).and_then(|s| s.split_once(':'));
    let elsewhere = owner.is_some_and(|(name, _)| Some(name) != branch && owned_elsewhere.contains(name));
    count = count.saturating_add(usize::from(!elsewhere));
  }
  Ok(count)
}

/// `git worktree list --porcelain` の出力から、いずれかの作業ツリーがチェックアウトしているブランチ名を集める。
/// 実体の無い（`prunable`）登録は持ち主として扱わない（その stash は安全側で数える）。
pub fn checked_out_branches(listing: &str) -> BTreeSet<String> {
  listing
    .split("\n\n")
    .filter(|entry| !entry.lines().any(|line| line.starts_with("prunable")))
    .flat_map(|entry| entry.lines().filter_map(|line| line.strip_prefix(BRANCH_LINE_PREFIX)))
    .map(str::to_string)
    .collect()
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeSet;

  use proptest::prelude::*;

  use super::{attributed_stash_count, checked_out_branches};

  const LIST: &str = "stash@{0}\tabc\tOn topic: wip\nstash@{1}\tdef\tWIP on other: 1234 subject\n\
stash@{2}\tghi\tWIP on topic: 5678 x: y\nstash@{3}\tjkl\tOn (no branch): detached\nstash@{4}\tmno\tcustom message\n\
stash@{5}\tpqr\tOn renamed-away: saved\n";

  fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_string()).collect()
  }

  #[test]
  fn excludes_only_stashes_of_branches_checked_out_elsewhere() {
    let live = set(&["topic", "other"]);
    assert_eq!(attributed_stash_count(LIST, Some("topic"), &live).expect("list"), 5, "all but `other`");
    assert_eq!(attributed_stash_count(LIST, Some("other"), &live).expect("list"), 4, "all but the two `topic`");
    assert_eq!(attributed_stash_count(LIST, None, &live).expect("list"), 3, "unattributable ones only");
    assert_eq!(attributed_stash_count(LIST, Some("topic"), &set(&[])).expect("list"), 6);
    assert_eq!(attributed_stash_count("", Some("topic"), &live).expect("empty"), 0);
  }

  #[test]
  fn rejects_lines_that_are_not_three_fields() {
    let live = set(&["topic"]);
    assert!(attributed_stash_count("stash@{0} On topic: x\n", Some("topic"), &live).is_err());
    assert!(attributed_stash_count("x\ty\tOn topic: x\n", Some("topic"), &live).is_err());
  }

  #[test]
  fn collects_branches_checked_out_by_live_worktrees() {
    let listing = "worktree /w/main\nHEAD abc\nbranch refs/heads/main\n\nworktree /w/a\nHEAD def\nbranch refs/heads/feature/x\n\n\
worktree /w/d\nHEAD 123\ndetached\n\nworktree /w/gone\nHEAD 456\nbranch refs/heads/gone\nprunable gitdir file points to non-existent location\n";
    assert_eq!(checked_out_branches(listing), set(&["main", "feature/x"]));
  }

  proptest! {
    #[test]
    fn never_panics(text in ".{0,200}", branch in proptest::option::of("[a-z]{1,5}")) {
      let _ = attributed_stash_count(&text, branch.as_deref(), &BTreeSet::new());
    }
  }
}
