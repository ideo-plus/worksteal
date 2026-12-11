//! `gh api graphql` に渡すクエリ本文。外部の値は本文に埋め込まず、すべて変数で渡す。
//!
//! 照会したリポジトリの `id` と、親・`blockedBy`・`closingIssuesReferences` の各 Issue の `repository { id }` を取り、
//! 別リポジトリの Issue を同じ番号のローカル Issue と取り違えないようにする。

use core::fmt::Write as _;

/// 1 回の `task_query` に入れる Issue の上限。超える分は呼び出し側が分割する。
pub const TASK_QUERY_MAX_ISSUES: usize = 50;

macro_rules! issue_fields {
  () => {
    "fragment WsIssue on Issue { number state updatedAt \
     labels(first: 100) { totalCount pageInfo { hasNextPage endCursor } nodes { name } } \
     parent { number repository { id } } \
     blockedBy(first: 100) { totalCount pageInfo { hasNextPage endCursor } \
     nodes { number state repository { id } } } }\n"
  };
}

macro_rules! pull_request_fields {
  () => {
    "fragment WsPullRequest on PullRequest { number state merged updatedAt headRefName isCrossRepository \
     mergeQueueEntry { state } \
     closingIssuesReferences(first: 100) { totalCount pageInfo { hasNextPage endCursor } \
     nodes { number repository { id } } } \
     timelineItems(itemTypes: [ADDED_TO_MERGE_QUEUE_EVENT, REMOVED_FROM_MERGE_QUEUE_EVENT], last: 1) { \
     nodes { __typename ... on AddedToMergeQueueEvent { createdAt } \
     ... on RemovedFromMergeQueueEvent { createdAt reason } } } }\n"
  };
}

/// 開いた Issue の 1 ページ（変数 `owner`・`name`・`endCursor`）。
pub const Q_ISSUES: &str = concat!(
  "query WsRepoIssues($owner: String!, $name: String!, $endCursor: String) {\n",
  "  rateLimit { cost remaining resetAt }\n",
  "  repository(owner: $owner, name: $name) {\n",
  "    id\n",
  "    issues(states: OPEN, first: 100, after: $endCursor, orderBy: {field: CREATED_AT, direction: ASC}) {\n",
  "      totalCount pageInfo { hasNextPage endCursor } nodes { ...WsIssue }\n",
  "    }\n",
  "  }\n",
  "}\n",
  issue_fields!()
);

/// 開いた PR の 1 ページ（変数 `owner`・`name`・`endCursor`）。`OPEN` だけを取る。
pub const Q_PRS: &str = concat!(
  "query WsRepoPullRequests($owner: String!, $name: String!, $endCursor: String) {\n",
  "  rateLimit { cost remaining resetAt }\n",
  "  repository(owner: $owner, name: $name) {\n",
  "    id\n",
  "    pullRequests(states: OPEN, first: 100, after: $endCursor, orderBy: {field: CREATED_AT, direction: ASC}) {\n",
  "      totalCount pageInfo { hasNextPage endCursor } nodes { ...WsPullRequest }\n",
  "    }\n",
  "  }\n",
  "}\n",
  pull_request_fields!()
);

/// 入れ子の接続の続き 1 ページ（変数 `owner`・`name`・`n`・`endCursor` と、どの接続かを選ぶ真偽値
/// `labels`・`blockedBy`・`closing`。ちょうど 1 つを真にする）。
pub const Q_MORE: &str = concat!(
  "query WsConnectionMore($owner: String!, $name: String!, $n: Int!, $endCursor: String, ",
  "$labels: Boolean!, $blockedBy: Boolean!, $closing: Boolean!) {\n",
  "  rateLimit { cost remaining resetAt }\n",
  "  repository(owner: $owner, name: $name) {\n",
  "    id\n",
  "    issue(number: $n) @skip(if: $closing) {\n",
  "      labels(first: 100, after: $endCursor) @include(if: $labels) {\n",
  "        totalCount pageInfo { hasNextPage endCursor } nodes { name }\n",
  "      }\n",
  "      blockedBy(first: 100, after: $endCursor) @include(if: $blockedBy) {\n",
  "        totalCount pageInfo { hasNextPage endCursor } nodes { number state repository { id } }\n",
  "      }\n",
  "    }\n",
  "    pullRequest(number: $n) @include(if: $closing) {\n",
  "      closingIssuesReferences(first: 100, after: $endCursor) {\n",
  "        totalCount pageInfo { hasNextPage endCursor } nodes { number repository { id } }\n",
  "      }\n",
  "    }\n",
  "  }\n",
  "}\n"
);

/// 1 タスク分のクエリ。Issue `i0`〜`i{n-1}`（変数 `$i0`…）と、`has_pr` なら PR `pr`（変数 `$pr`）を取る。
///
/// 本文は Issue の数と PR の有無だけで決まる。`issue_count` は [`TASK_QUERY_MAX_ISSUES`] で頭打ちにする。
pub fn task_query(issue_count: usize, has_pr: bool) -> String {
  let count = issue_count.min(TASK_QUERY_MAX_ISSUES);
  let mut text = String::from("query WsTask($owner: String!, $name: String!");
  for index in 0..count {
    let _ = write!(text, ", $i{index}: Int!");
  }
  if has_pr {
    text.push_str(", $pr: Int!");
  }
  text.push_str(") {\n  rateLimit { cost remaining resetAt }\n  repository(owner: $owner, name: $name) {\n    id\n");
  for index in 0..count {
    let _ = writeln!(text, "    i{index}: issue(number: $i{index}) {{ ...WsIssue }}");
  }
  if has_pr {
    text.push_str("    pr: pullRequest(number: $pr) { ...WsPullRequest }\n");
  }
  text.push_str("  }\n}\n");
  if count > 0 {
    text.push_str(issue_fields!());
  }
  if has_pr {
    text.push_str(pull_request_fields!());
  }
  text
}

#[cfg(test)]
mod tests {
  use super::{Q_ISSUES, Q_MORE, Q_PRS, TASK_QUERY_MAX_ISSUES, task_query};

  fn balanced(text: &str) -> bool {
    let mut depth = 0i64;
    for c in text.chars() {
      match c {
        | '{' | '(' | '[' => depth += 1,
        | '}' | ')' | ']' => depth -= 1,
        | _ => {},
      }
      if depth < 0 {
        return false;
      }
    }
    depth == 0
  }

  #[test]
  fn fixed_queries_are_balanced_and_open_only() {
    for query in [Q_ISSUES, Q_PRS, Q_MORE] {
      assert!(balanced(query), "{query}");
      assert!(query.contains("rateLimit { cost remaining resetAt }"));
    }
    assert!(Q_PRS.contains("pullRequests(states: OPEN"));
    assert!(!Q_PRS.contains("MERGED"));
    assert!(Q_PRS.contains("REMOVED_FROM_MERGE_QUEUE_EVENT], last: 1"));
    assert!(Q_ISSUES.contains("issues(states: OPEN"));
  }

  #[test]
  fn every_issue_reference_carries_its_repository() {
    let task = task_query(1, true);
    for query in [Q_ISSUES, Q_PRS, Q_MORE, task.as_str()] {
      assert!(query.contains("repository(owner: $owner, name: $name) {\n    id\n"), "{query}");
    }
    for query in [Q_ISSUES, task.as_str()] {
      assert!(query.contains("parent { number repository { id } }"), "{query}");
      assert!(query.contains("nodes { number state repository { id } }"), "{query}");
    }
    for query in [Q_PRS, task.as_str(), Q_MORE] {
      assert!(query.contains("nodes { number repository { id } }"), "{query}");
    }
    assert!(Q_MORE.contains("nodes { number state repository { id } }"));
  }

  #[test]
  fn task_query_depends_only_on_shape() {
    let two_with_pr = task_query(2, true);
    assert!(balanced(&two_with_pr));
    assert!(two_with_pr.contains("$i0: Int!, $i1: Int!, $pr: Int!"));
    assert!(two_with_pr.contains("i1: issue(number: $i1) { ...WsIssue }"));
    assert!(two_with_pr.contains("pr: pullRequest(number: $pr) { ...WsPullRequest }"));
    assert!(two_with_pr.contains("fragment WsIssue on Issue"));
    assert!(two_with_pr.contains("fragment WsPullRequest on PullRequest"));
    let pr_only = task_query(0, true);
    assert!(!pr_only.contains("WsIssue"), "unused fragments are a GraphQL error");
    let issues_only = task_query(1, false);
    assert!(!issues_only.contains("$pr") && !issues_only.contains("WsPullRequest"));
  }

  #[test]
  fn task_query_caps_at_fifty_issues() {
    let text = task_query(TASK_QUERY_MAX_ISSUES + 7, false);
    assert!(text.contains("$i49: Int!"));
    assert!(!text.contains("$i50"));
    assert!(balanced(&text));
  }
}
