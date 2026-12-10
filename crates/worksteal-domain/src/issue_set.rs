//! Aeneas 適合の明示的インデックス `while` ループによる `IssueNumber` 集合演算群。

use alloc::vec::Vec;

use crate::IssueNumber;

/// `IssueNumber` スライスを挿入ソート＋隣接重複除去で昇順正規化する。
pub fn normalize_issue_list(issues: &[IssueNumber]) -> Vec<IssueNumber> {
  let mut sorted: Vec<IssueNumber> = Vec::new();
  let mut i: usize = 0;
  while i < issues.len() {
    let val = issues[i];
    sorted.push(val);
    let mut j = sorted.len() - 1;
    while j > 0 && sorted[j - 1].get() > val.get() {
      sorted[j] = sorted[j - 1];
      j -= 1;
    }
    sorted[j] = val;
    i += 1;
  }

  let mut deduped: Vec<IssueNumber> = Vec::new();
  let mut k: usize = 0;
  while k < sorted.len() {
    let cur = sorted[k];
    if deduped.is_empty() || deduped[deduped.len() - 1] != cur {
      deduped.push(cur);
    }
    k += 1;
  }
  deduped
}

/// 昇順正規化済みの 2 つの `IssueNumber` スライスに共通要素があるかを 2 ポインタ走査で判定する。
pub fn has_common_issue(a: &[IssueNumber], b: &[IssueNumber]) -> bool {
  let mut i: usize = 0;
  let mut j: usize = 0;
  while i < a.len() && j < b.len() {
    let va = a[i].get();
    let vb = b[j].get();
    if va == vb {
      return true;
    } else if va < vb {
      i += 1;
    } else {
      j += 1;
    }
  }
  false
}

/// 昇順正規化済みスライスに特定の `IssueNumber` が含まれるかを線形走査で判定する。
pub fn contains_issue(sorted: &[IssueNumber], target: IssueNumber) -> bool {
  let mut i: usize = 0;
  while i < sorted.len() {
    let v = sorted[i].get();
    if v == target.get() {
      return true;
    }
    if v > target.get() {
      return false;
    }
    i += 1;
  }
  false
}

/// `blockers` から同一タスクの `linked` 内に包含される自己依存を除外し、昇順正規化して返す。
pub fn filter_internal_blockers(linked: &[IssueNumber], blockers: &[IssueNumber]) -> Vec<IssueNumber> {
  let norm_linked = normalize_issue_list(linked);
  let norm_blockers = normalize_issue_list(blockers);
  let mut external: Vec<IssueNumber> = Vec::new();
  let mut i: usize = 0;
  while i < norm_blockers.len() {
    let cur = norm_blockers[i];
    if !contains_issue(&norm_linked, cur) {
      external.push(cur);
    }
    i += 1;
  }
  external
}

/// `linked` の全要素が `closed` に含まれているか（または `linked` が空か）を判定する。
pub fn all_issues_closed(linked: &[IssueNumber], closed: &[IssueNumber]) -> bool {
  let norm_closed = normalize_issue_list(closed);
  let mut i: usize = 0;
  while i < linked.len() {
    if !contains_issue(&norm_closed, linked[i]) {
      return false;
    }
    i += 1;
  }
  true
}

/// `linked` のうち `closed` に含まれていない未クローズ Issue 一覧を昇順で返す。
pub fn collect_unclosed_issues(linked: &[IssueNumber], closed: &[IssueNumber]) -> Vec<IssueNumber> {
  let norm_closed = normalize_issue_list(closed);
  let mut unclosed: Vec<IssueNumber> = Vec::new();
  let mut i: usize = 0;
  while i < linked.len() {
    let cur = linked[i];
    if !contains_issue(&norm_closed, cur) {
      unclosed.push(cur);
    }
    i += 1;
  }
  unclosed
}
