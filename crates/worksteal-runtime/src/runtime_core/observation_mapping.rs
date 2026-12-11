//! スナップショットから `GitHubObservation` への写像（純関数）。タスクと Issue の対応は核しか知らない。
//!
//! - PR は「閉じる Issue の集合」を 1 タスクとして観測する（閉じる Issue のない PR は捨てる）。
//! - 既存タスクの Issue は、タスクの紐付く Issue 全体を 1 つの観測にまとめる（部分集合で上書きしない）。
//! - どのタスクにも属さない未クローズの Issue は、1 Issue＝1 タスクの新しい観測にする。

use worksteal_domain::{
  GitHubObservation, IssueNumber, ObservationSource, ObservedGitHubState, PrNumber, PriorityTier, RepoPool, Task,
  TaskKey, TimestampSecs,
};

use crate::{IssueSnapshot, PullRequestSnapshot};

/// 観測の取得元と取得開始時刻。
#[derive(Debug, Clone, Copy)]
pub(super) struct Fetch {
  pub(super) source: ObservationSource,
  pub(super) started_at: TimestampSecs,
}

/// リポジトリ（またはタスク）のスナップショットの観測。
pub(super) fn snapshot_observations(
  pool: Option<&RepoPool>,
  issues: &[IssueSnapshot],
  pull_requests: &[PullRequestSnapshot],
  fetch: Fetch,
) -> Vec<GitHubObservation> {
  let closed: Vec<IssueNumber> = issues.iter().filter(|i| i.closed).map(|i| i.number).collect();
  let mut covered: Vec<IssueNumber> = Vec::new();
  let mut out = Vec::new();
  for pr in pull_requests {
    let linked = normalized(&pr.closing_issues);
    if linked.is_empty() {
      continue;
    }
    covered.extend(linked.iter().copied());
    out.push(pr_observation(pool, pr, linked, &closed, fetch));
  }
  let mut grouped: Vec<TaskKey> = Vec::new();
  for issue in issues.iter().filter(|i| !i.closed && !covered.contains(&i.number)) {
    match owning_task(pool, None, &[issue.number]) {
      | Some(task) if !grouped.contains(&task.key) => {
        grouped.push(task.key);
        out.push(task_issue_observation(task, issues, fetch));
      },
      | Some(_) => {},
      | None => out.push(new_issue_observation(issue, fetch)),
    }
  }
  out
}

/// 閉じたことを観測した Issue（`verify_merged_issue_closures` に渡す）。
pub(super) fn closed_issues(issues: &[IssueSnapshot]) -> Vec<IssueNumber> {
  normalized(&issues.iter().filter(|i| i.closed).map(|i| i.number).collect::<Vec<_>>())
}

/// PR 番号か Issue でタスクを引く（完了していないタスクだけ）。
pub(super) fn owning_task<'a>(
  pool: Option<&'a RepoPool>,
  pr: Option<PrNumber>,
  issues: &[IssueNumber],
) -> Option<&'a Task> {
  pool?.tasks.iter().filter(|task| task.is_active()).find(|task| {
    (pr.is_some() && task.pr_number == pr) || task.linked_issues.iter().any(|issue| issues.contains(issue))
  })
}

fn pr_observation(
  pool: Option<&RepoPool>,
  pr: &PullRequestSnapshot,
  linked: Vec<IssueNumber>,
  closed: &[IssueNumber],
  fetch: Fetch,
) -> GitHubObservation {
  let closed_issues = linked.iter().copied().filter(|issue| closed.contains(issue)).collect();
  GitHubObservation {
    source: fetch.source,
    task_key: owning_task(pool, Some(pr.number), &linked).map(|task| task.key),
    linked_issues: linked,
    parent_issue: None,
    base_priority: None,
    blocked_by_issues: Vec::new(),
    closed_issues,
    pr_number: Some(pr.number),
    fetch_started_at: fetch.started_at,
    github_updated_at: pr.updated_at,
    delivery_id_hash: None,
    observed_state: pr.state,
  }
}

fn task_issue_observation(task: &Task, issues: &[IssueSnapshot], fetch: Fetch) -> GitHubObservation {
  let own: Vec<&IssueSnapshot> = issues.iter().filter(|i| task.linked_issues.contains(&i.number)).collect();
  let blockers: Vec<IssueNumber> = own.iter().flat_map(|i| i.blocked_by.iter().copied()).collect();
  let updated = own.iter().map(|i| i.updated_at).max().unwrap_or(fetch.started_at);
  GitHubObservation {
    source: fetch.source,
    task_key: Some(task.key),
    linked_issues: task.linked_issues.clone(),
    parent_issue: task.parent_issue,
    base_priority: None,
    blocked_by_issues: normalized(&blockers),
    closed_issues: Vec::new(),
    pr_number: task.pr_number,
    fetch_started_at: fetch.started_at,
    github_updated_at: updated,
    delivery_id_hash: None,
    observed_state: ObservedGitHubState::Open,
  }
}

fn new_issue_observation(issue: &IssueSnapshot, fetch: Fetch) -> GitHubObservation {
  GitHubObservation {
    source: fetch.source,
    task_key: None,
    linked_issues: vec![issue.number],
    parent_issue: issue.parent,
    base_priority: Some(if issue.is_bug { PriorityTier::BugFirst } else { PriorityTier::Normal }),
    blocked_by_issues: normalized(&issue.blocked_by),
    closed_issues: Vec::new(),
    pr_number: None,
    fetch_started_at: fetch.started_at,
    github_updated_at: issue.updated_at,
    delivery_id_hash: None,
    observed_state: ObservedGitHubState::Open,
  }
}

fn normalized(issues: &[IssueNumber]) -> Vec<IssueNumber> {
  let mut out = issues.to_vec();
  out.sort_unstable();
  out.dedup();
  out
}
