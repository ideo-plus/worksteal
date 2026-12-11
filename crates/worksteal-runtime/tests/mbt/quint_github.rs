//! Quint の `GitHubState`（Issue 番号はリポジトリをまたいで共通の空間）。

use std::collections::{BTreeMap, BTreeSet};

use crate::itf_value::ItfValue;

/// GitHub の状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuintGitHub {
  /// 閉じた Issue。
  pub closed_issues: BTreeSet<u64>,
  /// バグの Issue。
  pub bug_issues: BTreeSet<u64>,
  /// Issue → それを塞ぐ Issue。
  pub blocked_by: BTreeMap<u64, BTreeSet<u64>>,
}

impl QuintGitHub {
  /// レコードから読む。
  pub fn parse(value: &ItfValue) -> Result<Self, String> {
    let blocked_by = value
      .field("issue_blocked_by")?
      .map()?
      .iter()
      .map(|(issue, blockers)| Ok((issue.uint()?, blockers.uint_set()?.into_iter().collect())))
      .collect::<Result<_, String>>()?;
    Ok(Self {
      closed_issues: value.field("closed_issues")?.uint_set()?.into_iter().collect(),
      bug_issues: value.field("bug_issues")?.uint_set()?.into_iter().collect(),
      blocked_by,
    })
  }

  /// Issue を塞ぐ未解決の Issue（閉じたものを除く。GitHub アダプタは `OPEN` の依存だけを返す）。
  pub fn open_blockers_of(&self, issue: u64) -> Vec<u64> {
    self
      .blocked_by
      .get(&issue)
      .map_or_else(Vec::new, |set| set.iter().copied().filter(|b| !self.closed_issues.contains(b)).collect())
  }

  /// Quint の `inheritedBasePriority` の条件（紐付く Issue のどれかがバグ）。
  pub fn any_bug(&self, linked: &[u64]) -> bool {
    linked.iter().any(|i| self.bug_issues.contains(i))
  }
}
