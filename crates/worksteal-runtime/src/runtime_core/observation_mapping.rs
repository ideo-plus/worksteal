//! スナップショットから `GitHubObservation` への写像（純関数）。タスクと Issue の対応は核しか知らない。
//!
//! - PR は「閉じる Issue の集合」を 1 タスクとして観測する（閉じる Issue のない PR は捨てる）。
//! - 既存タスクの Issue は、タスクの紐付く Issue 全体を 1 つの観測にまとめる（部分集合で上書きしない）。
//! - どのタスクにも属さない未クローズの Issue は、1 Issue＝1 タスクの新しい観測にする（除外ラベルの Issue は作らない）。
//! - 既存タスクの除外ラベルは、紐付く Issue のどれかにラベルがあれば除外、なければ除外解除に揃える。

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
      | None if issue.excluded_by_label => {},
      | None => out.push(new_issue_observation(issue, fetch)),
    }
  }
  out
}

/// 除外ラベルの状態がスナップショットと食い違う既存タスクと、揃えるべき値（`true` なら除外）。
pub(super) fn label_exclusions(pool: Option<&RepoPool>, issues: &[IssueSnapshot]) -> Vec<(TaskKey, bool)> {
  let Some(pool) = pool else { return Vec::new() };
  pool
    .tasks
    .iter()
    .filter(|task| task.is_active())
    .filter_map(|task| {
      let own: Vec<&IssueSnapshot> = issues.iter().filter(|i| task.linked_issues.contains(&i.number)).collect();
      let labelled = own.iter().any(|i| i.excluded_by_label);
      (!own.is_empty() && labelled != task.excluded_by_label).then_some((task.key, labelled))
    })
    .collect()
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

#[cfg(test)]
mod tests {
  use worksteal_domain::{
    IssueNumber, MaxWorkers, ObservationSource, ObservedGitHubState, PrNumber, PriorityTier, RepoKey, RepoPool, Task,
    TaskKey, TimestampSecs,
  };

  use super::{Fetch, closed_issues, label_exclusions, snapshot_observations};
  use crate::{IssueSnapshot, PullRequestSnapshot};

  fn n(raw: u64) -> IssueNumber {
    IssueNumber::new(raw).expect("issue")
  }

  fn issue(raw: u64, closed: bool) -> IssueSnapshot {
    IssueSnapshot {
      number: n(raw),
      closed,
      is_bug: raw == 7,
      excluded_by_label: false,
      parent: None,
      blocked_by: Vec::new(),
      updated_at: TimestampSecs::new(raw),
    }
  }

  fn fetch() -> Fetch {
    Fetch { source: ObservationSource::GraphQlPoll, started_at: TimestampSecs::new(1_000) }
  }

  fn pool_with(tasks: &[(u64, &[u64])]) -> RepoPool {
    let mut pool = RepoPool::new(RepoKey::new(1).expect("repo"), MaxWorkers::new(1).expect("mw"));
    for (key, issues) in tasks {
      let linked: Vec<IssueNumber> = issues.iter().map(|i| n(*i)).collect();
      pool.tasks.push(Task::new(TaskKey::new(0, *key), &linked, None, &[], PriorityTier::Normal));
    }
    pool
  }

  #[test]
  fn an_unowned_open_issue_becomes_a_new_task_and_bugs_are_prioritised() {
    let observations = snapshot_observations(None, &[issue(5, false), issue(7, false), issue(9, true)], &[], fetch());
    let linked: Vec<_> = observations.iter().map(|o| (o.task_key, o.linked_issues.clone(), o.base_priority)).collect();
    assert_eq!(
      linked,
      vec![(None, vec![n(5)], Some(PriorityTier::Normal)), (None, vec![n(7)], Some(PriorityTier::BugFirst))],
      "closed issues create nothing"
    );
  }

  #[test]
  fn an_issue_of_a_multi_issue_task_keeps_the_whole_linked_set() {
    let pool = pool_with(&[(1, &[3, 4])]);
    let mut blocked = issue(4, false);
    blocked.blocked_by = vec![n(20), n(10), n(20)];
    let observations = snapshot_observations(Some(&pool), &[issue(3, false), blocked], &[], fetch());
    assert_eq!(observations.len(), 1, "both issues of the task fold into one observation");
    assert_eq!(observations[0].task_key, Some(TaskKey::new(0, 1)));
    assert_eq!(observations[0].linked_issues, vec![n(3), n(4)]);
    assert_eq!(observations[0].blocked_by_issues, vec![n(10), n(20)]);
    assert_eq!(observations[0].github_updated_at, TimestampSecs::new(4));
  }

  #[test]
  fn a_pull_request_observes_its_closing_issues_and_the_closed_subset() {
    let pool = pool_with(&[(1, &[3, 4])]);
    let pr = PullRequestSnapshot {
      number: PrNumber::new(30).expect("pr"),
      closing_issues: vec![n(4), n(3), n(4)],
      state: ObservedGitHubState::Merged,
      updated_at: TimestampSecs::new(99),
    };
    let unlinked =
      PullRequestSnapshot { closing_issues: Vec::new(), number: PrNumber::new(31).expect("pr"), ..pr.clone() };
    let issues = [issue(3, true), issue(4, false)];
    let observations = snapshot_observations(Some(&pool), &issues, &[pr, unlinked], fetch());
    assert_eq!(observations.len(), 1, "a PR without closing issues and issues covered by a PR add nothing");
    let observed = &observations[0];
    assert_eq!(observed.task_key, Some(TaskKey::new(0, 1)));
    assert_eq!((observed.linked_issues.clone(), observed.closed_issues.clone()), (vec![n(3), n(4)], vec![n(3)]));
    assert_eq!(
      (observed.pr_number, observed.observed_state),
      (Some(PrNumber::new(30).expect("pr")), ObservedGitHubState::Merged)
    );
    assert_eq!(closed_issues(&issues), vec![n(3)]);
  }

  #[test]
  fn a_repeated_poll_produces_the_same_observations() {
    let pool = pool_with(&[(1, &[3])]);
    let issues = [issue(3, false), issue(8, false)];
    assert_eq!(
      snapshot_observations(Some(&pool), &issues, &[], fetch()),
      snapshot_observations(Some(&pool), &issues, &[], fetch())
    );
  }

  #[test]
  fn label_excluded_issues_create_no_task_and_existing_tasks_follow_the_label() {
    let mut excluded = issue(5, false);
    excluded.excluded_by_label = true;
    assert!(snapshot_observations(None, std::slice::from_ref(&excluded), &[], fetch()).is_empty());
    let mut pool = pool_with(&[(1, &[5]), (2, &[6])]);
    assert_eq!(label_exclusions(Some(&pool), &[excluded.clone(), issue(6, false)]), vec![(TaskKey::new(0, 1), true)]);
    pool.tasks[0].excluded_by_label = true;
    assert_eq!(label_exclusions(Some(&pool), &[issue(5, false)]), vec![(TaskKey::new(0, 1), false)]);
    assert!(label_exclusions(Some(&pool), &[excluded]).is_empty(), "already in step");
  }
}
