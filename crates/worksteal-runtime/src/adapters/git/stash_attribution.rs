//! リポジトリ全体で共有される stash を作業ツリーへ帰属させる（未決 N4 の決定を、ブランチ名の変更に耐えるよう改めた）。

use std::collections::BTreeSet;

use crate::{PortError, PortErrorKind};

const HEADS_PREFIX: &str = "refs/heads/";

/// `git stash list --format=%gd%x09%H%x09%gs` の出力から、`branch` の作業ツリーに帰属させる stash を数える。
///
/// 件名が `On <name>: …` か `WIP on <name>: …` で、`<name>` が対象とは別の、いまも存在するローカルブランチ
/// （`branches` に含まれ `branch` と異なる）のときだけ、そのブランチの stash として数えない。
/// それ以外（対象のブランチ、改名・削除で消えた名前、`(no branch)`、どちらの形でもない件名）は持ち主を示せないので、
/// 差分を黙殺しないよう対象に数える。タブ区切り 3 欄でない行は `Malformed`。
pub fn attributed_stash_count(
  stash_list: &str,
  branch: Option<&str>,
  branches: &BTreeSet<String>,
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
    let elsewhere = owner.is_some_and(|(name, _)| Some(name) != branch && branches.contains(name));
    count = count.saturating_add(usize::from(!elsewhere));
  }
  Ok(count)
}

/// `git for-each-ref --format=%(refname) refs/heads/` の出力から、ローカルブランチ名を集める。
pub fn local_branches(listing: &str) -> BTreeSet<String> {
  listing.lines().filter_map(|line| line.strip_prefix(HEADS_PREFIX)).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeSet;

  use proptest::prelude::*;

  use super::{attributed_stash_count, local_branches};

  const LIST: &str = "stash@{0}\tabc\tOn topic: wip\nstash@{1}\tdef\tWIP on other: 1234 subject\n\
stash@{2}\tghi\tWIP on topic: 5678 x: y\nstash@{3}\tjkl\tOn (no branch): detached\nstash@{4}\tmno\tcustom message\n\
stash@{5}\tpqr\tOn renamed-away: saved\n";

  fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_string()).collect()
  }

  #[test]
  fn excludes_only_stashes_of_other_existing_branches() {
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
  fn collects_local_branch_names() {
    assert_eq!(local_branches("refs/heads/main\nrefs/heads/feature/x\n"), set(&["main", "feature/x"]));
  }

  proptest! {
    #[test]
    fn never_panics(text in ".{0,200}", branch in proptest::option::of("[a-z]{1,5}")) {
      let _ = attributed_stash_count(&text, branch.as_deref(), &BTreeSet::new());
    }
  }
}
