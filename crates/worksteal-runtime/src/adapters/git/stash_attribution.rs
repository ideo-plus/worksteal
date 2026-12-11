//! リポジトリ全体で共有される stash を、件名のブランチ名で作業ツリーへ帰属させる（未決 N4 の決定）。

use crate::{PortError, PortErrorKind};

const NO_BRANCH: &str = "(no branch)";

/// `git stash list --format=%gd%x09%H%x09%gs` の出力から、`branch` の作業ツリーに帰属する stash を数える。
///
/// 件名が `On <branch>: …` か `WIP on <branch>: …` で、`<branch>` が対象のブランチと一致するものだけを数える。
/// `(no branch)` の項目は、対象が detached HEAD（`branch == None`）のときだけ数える。
/// どちらの形でもない件名は帰属できないので数えない。タブ区切り 3 欄でない行は `Malformed`。
pub fn attributed_stash_count(stash_list: &str, branch: Option<&str>) -> Result<usize, PortError> {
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
    let belongs = match (owner.map(|(name, _)| name), branch) {
      | (Some(NO_BRANCH), None) => true,
      | (Some(name), Some(target)) => name == target,
      | _ => false,
    };
    count = count.saturating_add(usize::from(belongs));
  }
  Ok(count)
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::attributed_stash_count;

  const LIST: &str = "stash@{0}\tabc\tOn topic: wip\nstash@{1}\tdef\tWIP on other: 1234 subject\n\
stash@{2}\tghi\tWIP on topic: 5678 x: y\nstash@{3}\tjkl\tOn (no branch): detached\nstash@{4}\tmno\tcustom message\n";

  #[test]
  fn counts_only_stashes_named_after_the_branch() {
    assert_eq!(attributed_stash_count(LIST, Some("topic")).expect("list"), 2);
    assert_eq!(attributed_stash_count(LIST, Some("other")).expect("list"), 1);
    assert_eq!(attributed_stash_count(LIST, Some("top")).expect("list"), 0);
    assert_eq!(attributed_stash_count(LIST, None).expect("list"), 1);
    assert_eq!(attributed_stash_count("", Some("topic")).expect("empty"), 0);
  }

  #[test]
  fn rejects_lines_that_are_not_three_fields() {
    assert!(attributed_stash_count("stash@{0} On topic: x\n", Some("topic")).is_err());
    assert!(attributed_stash_count("x\ty\tOn topic: x\n", Some("topic")).is_err());
  }

  proptest! {
    #[test]
    fn never_panics(text in ".{0,200}", branch in proptest::option::of("[a-z]{1,5}")) {
      let _ = attributed_stash_count(&text, branch.as_deref());
    }
  }
}
