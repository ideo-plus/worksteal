//! PR とその Issue をまとめ、別のタスクへの観測は独立に適用する。
use std::collections::{BTreeMap, BTreeSet};

use super::observation_mapping::owning_task;
use super::{CommitSink, RuntimeCore};
use crate::{IssueSnapshot, PullRequestSnapshot, RepoSnapshot, TaskSnapshotRequest};
use worksteal_domain::{IssueNumber, TaskKey};

impl<S: CommitSink> RuntimeCore<S> {
  /// 元のPR配送が閉鎖確認の終了をまたいだ場合も、そのグループの証拠は受領時のタスクに属する。
  pub(super) fn completed_refetch_owner(
    &self,
    original: Option<&crate::TaskUlid>,
    group: &RepoSnapshot,
  ) -> Option<&worksteal_domain::Task> {
    let key = original?.to_key();
    self.pool(&group.repo)?.tasks.iter().find(|task| {
      task.key == key
        && task.state == worksteal_domain::TaskState::Completed
        && (!group.pull_requests.is_empty() || group.issues.iter().any(|i| task.linked_issues.contains(&i.number)))
    })
  }

  /// 受領後に移ったIssueは取り直しで上書きしない。引き継いだタスクの全件閉鎖は別の観測で確認する。
  pub(super) fn filter_reassigned_issues(
    &self,
    order: &crate::RefetchOrder,
    snapshot: &mut RepoSnapshot,
  ) -> BTreeSet<TaskKey> {
    let pool = self.pool(&order.request.repo);
    let mut reassigned: BTreeSet<_> = order.reassigned_issues.iter().copied().collect();
    let mut successors = BTreeSet::new();
    for (number, expected) in order.request.issues.iter().zip(&order.issue_owners) {
      if let (Some(previous), Some(current)) = (expected, owning_task(pool, None, &[*number]))
        && (previous.to_key() != current.key || reassigned.contains(number))
      {
        reassigned.insert(*number);
        successors.insert(current.key);
      }
    }
    snapshot.issues.retain(|issue| !reassigned.contains(&issue.number));
    snapshot.pull_requests.retain(|pr| {
      !pr.closing_issues.iter().any(|n| reassigned.contains(n))
        && !owning_task(pool, Some(pr.number), &[]).is_some_and(|t| successors.contains(&t.key))
    });
    successors
  }

  pub(super) fn refetch_groups(
    &self,
    request: &TaskSnapshotRequest,
    mut snapshot: RepoSnapshot,
    original: Option<&crate::TaskUlid>,
  ) -> Vec<RepoSnapshot> {
    let wide = request.pr.is_none() && request.issues.is_empty();
    let pool = self.pool(&request.repo);
    if !wide {
      let linked_pr = |pr_num| {
        request.pr.is_none()
          && owning_task(pool, Some(pr_num), &[])
            .is_some_and(|task| task.linked_issues.iter().any(|n| request.issues.contains(n)))
      };
      snapshot.pull_requests.retain(|pr| Some(pr.number) == request.pr || linked_pr(pr.number));
      snapshot.issues.retain(|i| {
        request.issues.contains(&i.number)
          || owning_task(pool, None, &[i.number])
            .is_some_and(|task| task.linked_issues.iter().any(|n| request.issues.contains(n)))
      });
    }
    let bound_pr =
      original.and_then(|id| pool?.tasks.iter().find(|task| task.key == id.to_key() && task.pr_number == request.pr));
    let base = RepoSnapshot {
      repo: snapshot.repo,
      fetch_started_at: snapshot.fetch_started_at,
      issues: Vec::new(),
      pull_requests: Vec::new(),
    };
    let mut groups = Vec::new();
    for pr in snapshot.pull_requests {
      if let Some(joined) = join_pr(
        bound_pr.or_else(|| owning_task(pool, Some(pr.number), &pr.closing_issues)),
        pr,
        &snapshot.issues,
        &request.issues,
        &base,
      ) {
        groups.push(joined);
      }
    }
    let mut owners: BTreeMap<(Option<TaskKey>, Option<IssueNumber>), RepoSnapshot> = BTreeMap::new();
    for issue in snapshot.issues {
      let owner = owning_task(pool, None, &[issue.number]).map(|t| t.key);
      let key = (owner, owner.is_none().then_some(issue.number));
      owners.entry(key).or_insert_with(|| base.clone()).issues.push(issue);
    }
    groups.extend(owners.into_values());
    if wide && groups.is_empty() {
      groups.push(base);
    }
    groups
  }
}

fn join_pr(
  owner: Option<&worksteal_domain::Task>,
  pr: PullRequestSnapshot,
  issues: &[IssueSnapshot],
  required: &[IssueNumber],
  base: &RepoSnapshot,
) -> Option<RepoSnapshot> {
  let belongs = |n: &IssueNumber| pr.closing_issues.contains(n) || owner.is_some_and(|t| t.linked_issues.contains(n));
  if required.iter().filter(|n| belongs(n)).any(|n| !issues.iter().any(|i| i.number == *n)) {
    return None;
  }
  let mut group = base.clone();
  group.issues.extend(issues.iter().filter(|i| belongs(&i.number)).cloned());
  group.pull_requests.push(pr);
  Some(group)
}
