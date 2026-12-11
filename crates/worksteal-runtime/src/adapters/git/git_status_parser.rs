//! `git status --porcelain=v2 --branch --untracked-files=all --ignore-submodules=none` の純関数パーサ。

use super::PorcelainSummary;
use crate::{PortError, PortErrorKind};

const DETACHED: &str = "(detached)";

/// 出力を要約する。`# branch.head` が無い・2 回ある、先頭が `#`・`1`・`2`・`u`・`?` 以外の行、
/// 区切りの空白が無い行は `Malformed`（読み違えて未 push 差分を見落とさない）。
pub fn parse_porcelain_v2(text: &str) -> Result<PorcelainSummary, PortError> {
  let mut summary = PorcelainSummary::default();
  let mut head_seen = false;
  for line in text.split('\n').filter(|line| !line.is_empty()) {
    let Some((tag, rest)) = line.split_once(' ') else { return Err(malformed("line without a field separator")) };
    match tag {
      | "#" => read_header(&mut summary, &mut head_seen, rest)?,
      | "1" | "2" | "u" => summary.tracked_changes = summary.tracked_changes.saturating_add(1),
      | "?" => summary.untracked = summary.untracked.saturating_add(1),
      | _ => return Err(malformed("unknown line kind")),
    }
  }
  if head_seen { Ok(summary) } else { Err(malformed("missing branch.head")) }
}

fn read_header(summary: &mut PorcelainSummary, head_seen: &mut bool, rest: &str) -> Result<(), PortError> {
  if let Some(head) = rest.strip_prefix("branch.head ") {
    if *head_seen || head.is_empty() {
      return Err(malformed("branch.head must appear exactly once"));
    }
    *head_seen = true;
    summary.branch = (head != DETACHED).then(|| head.to_string());
  } else if let Some(upstream) = rest.strip_prefix("branch.upstream ") {
    summary.upstream = Some(upstream.to_string());
  }
  Ok(())
}

fn malformed(why: &str) -> PortError {
  PortError::new(PortErrorKind::Malformed, &format!("git status: {why}"))
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::parse_porcelain_v2;

  #[test]
  fn summarises_each_line_kind() {
    let text = "# branch.oid abc\n# branch.head topic\n# branch.ab +1 -0\n\
1 M. N... 100644 100644 100644 a b f1\n1 .M N... 100644 100644 100644 a b f2\n\
2 R. N... 100644 100644 100644 a b R100 new\told\nu UU N... 1 1 1 1 a b c f3\n? new\n? d/e/f\n";
    let summary = parse_porcelain_v2(text).expect("status");
    assert_eq!(summary.branch.as_deref(), Some("topic"));
    assert_eq!(summary.upstream, None);
    assert_eq!((summary.tracked_changes, summary.untracked), (4, 2));
    let tracking = parse_porcelain_v2("# branch.head topic\n# branch.upstream origin/main\n").expect("status");
    assert_eq!(tracking.upstream.as_deref(), Some("origin/main"));
  }

  #[test]
  fn detects_detached_head_and_clean_trees() {
    let detached = parse_porcelain_v2("# branch.oid abc\n# branch.head (detached)\n").expect("status");
    assert!(detached.is_detached());
    let clean = parse_porcelain_v2("# branch.oid (initial)\n# branch.head main\n").expect("status");
    assert_eq!((clean.branch.as_deref(), clean.tracked_changes, clean.untracked), (Some("main"), 0, 0));
  }

  #[test]
  fn unknown_or_missing_lines_fail_closed() {
    for bad in [
      "",
      "# branch.oid abc\n",
      "# branch.head a\n# branch.head b\n",
      "# branch.head a\n! ignored\n",
      "# branch.head a\nX what\n",
      "# branch.head a\n1\n",
      "# branch.head \n",
    ] {
      assert!(parse_porcelain_v2(bad).is_err(), "{bad:?}");
    }
  }

  proptest! {
    #[test]
    fn never_panics(text in "[#12u?! a-z()\\n.]{0,200}") {
      let _ = parse_porcelain_v2(&text);
    }

    #[test]
    fn never_panics_on_any_string(text in ".{0,200}") {
      let _ = parse_porcelain_v2(&text);
    }
  }
}
