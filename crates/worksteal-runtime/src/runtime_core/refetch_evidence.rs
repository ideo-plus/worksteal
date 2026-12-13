//! 先行配送を個別に照合するための対象別の証拠。
use super::observation_mapping::owning_task;
use super::{CommitSink, RuntimeCore};
use crate::{IssueObservation, RefetchOrder, RepoSnapshot};
use std::collections::BTreeMap;
use worksteal_domain::TimestampSecs;
impl<S: CommitSink> RuntimeCore<S> {
  /// 所有権の確定と同じ取引で保留配送に印を残す。以後の所属なし観測はこの印を変えない。
  pub(super) fn record_issue_transfers(&self, step: &crate::PreparedStep, batch: &mut crate::CommitBatch) {
    if self.refetch.is_empty() {
      return;
    }
    let owners = committed_owners(step, &batch.issue_observations);
    if owners.is_empty() {
      return;
    }
    let mut updates: BTreeMap<_, _> = batch.refetch.drain(..).map(|order| (order.delivery.clone(), order)).collect();
    for pending in self.refetch.values() {
      let Some(current) = owners.get(&pending.request.repo) else { continue };
      for (n, expected) in pending.request.issues.iter().zip(&pending.issue_owners) {
        if expected.as_ref().zip(current.get(n)).is_some_and(|(a, b)| a.to_key() != *b)
          && !pending.reassigned_issues.contains(n)
        {
          let order = updates.entry(pending.delivery.clone()).or_insert_with(|| pending.clone());
          order.reassigned_issues.push(*n);
          order.covered_issues.retain(|covered| covered != n);
          if batch.refetch_done.as_ref() == Some(&pending.delivery) {
            batch.refetch_done = None;
          }
        }
      }
    }
    batch.refetch = updates.into_values().collect();
  }

  pub(super) fn apply_poll(&mut self, mut snapshot: RepoSnapshot, now: TimestampSecs, out: &mut super::RuntimeOutputs) {
    snapshot.issues.retain(|i| {
      self
        .issue_observations
        .get(&(snapshot.repo.clone(), i.number))
        .is_none_or(|f| f.accepts(i, snapshot.fetch_started_at, true))
    });
    if snapshot.issues.is_empty() && snapshot.pull_requests.is_empty() {
      return;
    }
    let request = crate::TaskSnapshotRequest { repo: snapshot.repo.clone(), issues: Vec::new(), pr: None };
    let mut applied_issues = std::collections::BTreeSet::new();
    for mut group in self.refetch_groups(&request, snapshot, None) {
      group.issues.retain(|i| !applied_issues.contains(&i.number));
      if group.issues.is_empty()
        && group
          .pull_requests
          .iter()
          .all(|pr| pr.closing_issues.is_empty() && owning_task(self.pool(&group.repo), Some(pr.number), &[]).is_none())
      {
        continue;
      }
      if let Some((step, batch)) = self.prepare_observed(&group, None, &Default::default(), now, out)
        && self.commit_step(step, batch, out).is_some()
      {
        applied_issues.extend(group.issues.iter().map(|i| i.number));
      }
      if out.fatal.is_some() {
        break;
      }
    }
  }
  pub(super) fn record_response_floor(
    &mut self,
    order: &mut RefetchOrder,
    snapshot: Option<&RepoSnapshot>,
    now: TimestampSecs,
    out: &mut super::RuntimeOutputs,
  ) -> bool {
    let Some(snapshot) = snapshot.filter(|s| s.repo == order.request.repo) else {
      return true;
    };
    !order.remember_source_floor(snapshot)
      || self.record_side(
        crate::CommitBatch { refetch: vec![order.clone()], ..crate::CommitBatch::default() },
        now,
        out,
      )
  }
  pub(super) fn has_current_input(&self, order: &RefetchOrder, snapshot: &RepoSnapshot, revision: u64) -> bool {
    if snapshot.repo != order.request.repo || snapshot.fetch_started_at < order.required_at {
      return false;
    }
    let issues = snapshot.issues.iter().any(|issue| {
      let key = (snapshot.repo.clone(), issue.number);
      let ordered = self.issue_revisions.get(&key).is_none_or(|v| *v <= revision);
      order.request.issues.contains(&issue.number)
        && self.issue_observations.get(&key).is_none_or(|f| f.accepts(issue, snapshot.fetch_started_at, ordered))
    });
    issues
      || snapshot.pull_requests.iter().any(|pr| {
        Some(pr.number) == order.request.pr
          && owning_task(self.pool(&snapshot.repo), Some(pr.number), &pr.closing_issues)
            .and_then(|t| t.last_github_updated_at)
            .is_none_or(|at| pr.updated_at >= at)
      })
  }

  pub(super) fn has_successor_issue_owner(
    &self,
    completed: worksteal_domain::TaskKey,
    snapshot: &RepoSnapshot,
  ) -> bool {
    snapshot.issues.iter().any(|issue| {
      owning_task(self.pool(&snapshot.repo), None, &[issue.number]).is_some()
        || self
          .issue_observations
          .get(&(snapshot.repo.clone(), issue.number))
          .and_then(|fact| fact.task.as_ref())
          .is_some_and(|id| id.to_key() != completed)
    })
  }

  pub(super) fn has_refetch_evidence(&self, order: &RefetchOrder, applying: &[IssueObservation]) -> bool {
    order.satisfied()
      && order.request.issues.iter().zip(&order.issue_required_at).all(|(n, (min, source))| {
        if let Some(fact) = applying.iter().find(|f| &f.number == n) {
          return order.accepts_issue_owner(fact) && fact.updated_at >= *source && fact.fetch_started_at >= *min;
        }
        self.issue_observations.get(&(order.request.repo.clone(), *n)).is_some_and(|fact| {
          let pool = self.pool(&order.request.repo);
          let owner = owning_task(pool, None, &[*n]);
          let belongs = match (&fact.task, owner) {
            | (Some(id), Some(task)) => id.to_key() == task.key,
            | (Some(id), None) => {
              pool.is_some_and(|p| p.tasks.iter().any(|t| t.key == id.to_key() && t.linked_issues.contains(n)))
            },
            | (None, None) => true,
            | (None, Some(_)) => false,
          };
          order.accepts_issue_owner(fact) && fact.updated_at >= *source && fact.fetch_started_at >= *min && belongs
        })
      })
  }
  pub(super) fn covered_by(
    &self,
    order: &crate::RefetchOrder,
    facts: &[IssueObservation],
    pr: Option<(worksteal_domain::PrNumber, &crate::TaskUlid)>,
  ) -> Vec<crate::RefetchOrder> {
    // 取得元の世代は応答の入口で検証済み。別の対象への新着で先行義務全体の世代が進んでも、
    // 今回実際に取得した対象には適用の証拠を残せる。今後の重複受領は重なる対象の証拠だけを消す。
    let scope = &order.request;
    let mut covered = Vec::new();
    for prior in self.refetch.values().filter(|p| p.received_seq < order.received_seq && p.overlaps(scope)) {
      let mut updated = prior.clone();
      updated.cover(facts, pr);
      if updated != *prior {
        covered.push(updated);
      }
    }
    covered
  }
}

fn committed_owners<'a>(
  step: &'a crate::PreparedStep,
  facts: &'a [IssueObservation],
) -> BTreeMap<&'a crate::RepoId, BTreeMap<worksteal_domain::IssueNumber, worksteal_domain::TaskKey>> {
  let mut owners = BTreeMap::new();
  for fact in facts {
    if let Some(owner) = &fact.task {
      owners.entry(&fact.repo).or_insert_with(BTreeMap::new).insert(fact.number, owner.to_key());
    }
  }
  for pool in step.pools() {
    if let Some(repo) = step.interns().repo_id(pool.repo_key) {
      let current = owners.entry(repo).or_default();
      for task in pool.tasks.iter().filter(|t| t.is_active()) {
        current.extend(task.linked_issues.iter().map(|n| (*n, task.key)));
      }
    }
  }
  owners
}
