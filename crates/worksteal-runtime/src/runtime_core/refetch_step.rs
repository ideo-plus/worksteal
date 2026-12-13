//! Webhook の受領、対象の取得、観測適用を配送キーで結ぶ。

use std::collections::BTreeSet;
use worksteal_domain::{
  DomainEvent, GitHubObservation, IssueNumber, ObservationSource, ObservedGitHubState, PrNumber, TaskKey, TaskState,
  TimestampSecs,
};

use super::observation_mapping::{Fetch, closed_issues, label_exclusions, owning_task, snapshot_observations};
use super::{CommitSink, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::{CommitBatch, GatewayCommand, ObservationCommand, PortError, RepoId, RepoSnapshot, TaskCommand};

/// 1 回の周期駆動で発行する再取得件数の上限（通常入力の長時間滞留を防ぐ）。
const REFETCH_BATCH_LIMIT: usize = 8;

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn queue_refetch(
    &mut self,
    mut batch: CommitBatch,
    repo: &RepoId,
    pr: Option<PrNumber>,
    issues: &[IssueNumber],
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let delivery = self.add_refetch(&mut batch, repo, pr, issues, now, false);
    let extra = match &delivery {
      | Some(parent) if pr.is_none() && !issues.is_empty() => {
        self.add_multi_pr_refetches(&mut batch, repo, parent, issues, now)
      },
      | _ => Vec::new(),
    };
    if self.record_side(batch, now, out) {
      if let Some(delivery) = delivery {
        self.issue_fetch(delivery, now, out);
      }
      for derived in extra {
        self.issue_fetch(derived, now, out);
      }
    }
  }

  pub(super) fn retry_fetches(&mut self, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let mut due: Vec<_> = self
      .refetch
      .keys()
      .filter(|id| {
        let order = &self.refetch[*id];
        self.settings(&order.request.repo).is_some() && self.is_refetch_actionable(order)
      })
      .map(|id| (self.fetch_deadlines.get(id).copied(), id.clone()))
      .filter(|(deadline, _)| deadline.is_none_or(|deadline| deadline <= now))
      .collect();
    // 未取得、次いで期限の古いものから進める。各駆動の発行数を抑え、通常入力を長時間止めない。
    due.sort_unstable();
    for (_, delivery) in due.into_iter().take(REFETCH_BATCH_LIMIT) {
      self.issue_fetch(delivery, now, out);
    }
  }

  fn is_refetch_actionable(&self, order: &crate::RefetchOrder) -> bool {
    if order.request.pr.is_none() && order.request.issues.is_empty() {
      return true;
    }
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
    let has_issue = order.request.issues.iter().any(|n| !reassigned.contains(n));
    let all_issues_reassigned = !order.request.issues.is_empty() && !has_issue;
    let has_pr = order.request.pr.is_some_and(|pr| {
      !all_issues_reassigned
        && !owning_task(pool, Some(pr), &[]).is_some_and(|t| {
          successors.contains(&t.key) || order.task.as_ref().is_some_and(|expected| expected.to_key() != t.key)
        })
    });
    has_issue || has_pr
  }

  pub(super) fn issue_fetch(&mut self, delivery: crate::WebhookKey, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let created = self.ensure_multi_pr_refetches(&delivery, now, out);
    if out.fatal.is_some() {
      return;
    }
    if let Some(order) = self.refetch.get(&delivery)
      && self.settings(&order.request.repo).is_some()
    {
      self
        .issued_fetches
        .entry(delivery.clone())
        .or_default()
        .entry(order.generation)
        .or_insert(self.observation_revision);
      self.fetch_deadlines.insert(delivery, TimestampSecs::new(now.get().saturating_add(5)));
      let mut outgoing = order.clone();
      self.expand_issue_only_fetch(&mut outgoing);
      Self::request(out, PortRequest::Refetch(outgoing));
    }
    for derived in created {
      self.issue_fetch(derived, now, out);
    }
  }

  fn ensure_multi_pr_refetches(
    &mut self,
    delivery: &crate::WebhookKey,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Vec<crate::WebhookKey> {
    let Some(order) = self.refetch.get(delivery).cloned() else { return Vec::new() };
    if order.request.pr.is_some() || order.request.issues.is_empty() || self.settings(&order.request.repo).is_none() {
      return Vec::new();
    }
    let mut batch = CommitBatch::default();
    let created = self.add_multi_pr_refetches(&mut batch, &order.request.repo, delivery, &order.request.issues, now);
    if created.is_empty() || !self.record_side(batch, now, out) {
      return Vec::new();
    }
    created
  }

  fn expand_issue_only_fetch(&self, outgoing: &mut crate::RefetchOrder) {
    if outgoing.request.pr.is_some() || outgoing.request.issues.is_empty() {
      return;
    }
    let Some(pool) = self.pool(&outgoing.request.repo) else { return };
    let mut expanded = outgoing.request.issues.clone();
    let mut linked_prs = BTreeSet::new();
    for n in &outgoing.request.issues {
      if let Some(task) = owning_task(Some(pool), None, &[*n]) {
        expanded.extend(task.linked_issues.iter().copied());
        if task.state != TaskState::AwaitingIssueClose
          && let Some(pr) = task.pr_number
        {
          linked_prs.insert(pr);
        }
      }
    }
    expanded.sort_unstable();
    expanded.dedup();
    outgoing.request.issues = expanded;
    if linked_prs.len() == 1 {
      outgoing.request.pr = linked_prs.into_iter().next();
    }
  }

  pub(super) fn on_refetched(
    &mut self,
    receipt: (crate::WebhookKey, u64, u64),
    outcome: (Result<RepoSnapshot, PortError>, Option<crate::ClosedPullRequest>),
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let (delivery, generation, received_seq) = receipt;
    let (result, closed_unmerged_pr) = outcome;
    let Some(mut order) = self.refetch.get(&delivery).cloned() else { return };
    if order.received_seq != received_seq {
      return;
    }
    let Some(revision) = self.issued_fetches.get_mut(&delivery).and_then(|issued| issued.remove(&generation)) else {
      return;
    };
    let covered = self.has_refetch_evidence(&order, &[]);
    let apply_current = generation == order.generation
      && result.as_ref().is_ok_and(|s| {
        self.has_current_input(&order, s, revision) || self.accepts_closed_pr(&order, s, closed_unmerged_pr)
      });
    if (generation != order.generation || (covered && apply_current))
      && !self.record_response_floor(&mut order, result.as_ref().ok(), now, out)
    {
      return;
    }
    if covered && !apply_current && self.has_refetch_evidence(&order, &[]) {
      self.record_side(CommitBatch { refetch_done: Some(delivery), ..CommitBatch::default() }, now, out);
      return;
    }
    if order.generation != generation {
      return;
    }
    let snapshot = match result {
      | Ok(s) => s,
      | Err(error) => return self.on_fetch_failed(order.request.repo.clone(), order.task, &error, now, out),
    };
    self.apply_refetch_response(order, snapshot, closed_unmerged_pr, revision, now, out);
  }

  fn accepts_closed_pr(
    &self,
    order: &crate::RefetchOrder,
    snapshot: &RepoSnapshot,
    closed_unmerged_pr: Option<crate::ClosedPullRequest>,
  ) -> bool {
    let Some(closed) = closed_unmerged_pr else { return false };
    if snapshot.repo != order.request.repo
      || snapshot.fetch_started_at < order.required_at
      || order.request.pr != Some(closed.number)
    {
      return false;
    }
    let owner = order
      .task
      .as_ref()
      .and_then(|id| self.pool(&order.request.repo)?.tasks.iter().find(|t| t.key == id.to_key()))
      .or_else(|| owning_task(self.pool(&order.request.repo), Some(closed.number), &[]));
    owner.and_then(|t| t.last_github_updated_at).is_none_or(|at| closed.updated_at >= at)
  }

  fn retain_fresh_issues(&self, order: &crate::RefetchOrder, snapshot: &mut RepoSnapshot, revision: u64) {
    snapshot.issues.retain(|issue| {
      let key = (snapshot.repo.clone(), issue.number);
      let ordered = self.issue_revisions.get(&key).is_none_or(|observed| *observed <= revision);
      issue.updated_at >= order.source_floor(issue.number)
        && self.issue_observations.get(&key).is_none_or(|fact| fact.accepts(issue, snapshot.fetch_started_at, ordered))
    });
  }

  fn finish_closed_pr_only(
    &mut self,
    order: crate::RefetchOrder,
    confirmed: bool,
    complete: bool,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    if !confirmed {
      return;
    }
    let batch = if complete && self.has_refetch_evidence(&order, &[]) {
      CommitBatch { refetch_done: Some(order.delivery), ..CommitBatch::default() }
    } else {
      CommitBatch { refetch: vec![order], ..CommitBatch::default() }
    };
    self.record_side(batch, now, out);
  }

  fn apply_refetch_response(
    &mut self,
    mut order: crate::RefetchOrder,
    mut snapshot: RepoSnapshot,
    closed_unmerged_pr: Option<crate::ClosedPullRequest>,
    revision: u64,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    if snapshot.repo != order.request.repo || snapshot.fetch_started_at < order.required_at {
      return;
    }
    let confirmed_closed_pr = self.accepts_closed_pr(&order, &snapshot, closed_unmerged_pr);
    let count = snapshot.issues.len();
    let successors = self.filter_reassigned_issues(&order, &mut snapshot);
    self.retain_fresh_issues(&order, &mut snapshot, revision);
    let complete = successors.is_empty()
      && count == snapshot.issues.len()
      && order.request.issues.iter().all(|n| snapshot.issues.iter().any(|i| i.number == *n))
      && order.request.pr.is_none_or(|n| snapshot.pull_requests.iter().any(|pr| pr.number == n) || confirmed_closed_pr);
    let groups = self.refetch_groups(&order.request, snapshot, order.task.as_ref());
    if confirmed_closed_pr && let Some(pr_num) = order.request.pr {
      order.cover_closed_unmerged_pr(pr_num);
    }
    if groups.is_empty() {
      self.finish_closed_pr_only(order, confirmed_closed_pr, complete, now, out);
      return;
    }
    self.apply_refetch_groups(order, &groups, &successors, complete, now, out);
  }

  fn apply_refetch_groups(
    &mut self,
    mut order: crate::RefetchOrder,
    groups: &[RepoSnapshot],
    successors: &BTreeSet<TaskKey>,
    mut complete: bool,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let mut applied_issues = BTreeSet::new();
    for (index, group) in groups.iter().enumerate() {
      let mut filtered = group.clone();
      filtered.issues.retain(|i| !applied_issues.contains(&i.number));
      if !group.issues.is_empty() && filtered.pull_requests.is_empty() && filtered.issues.is_empty() {
        continue;
      }
      let next_applied = applied_after(&applied_issues, &filtered);
      let may_finish = complete && !has_remaining_groups(&groups[index + 1..], &next_applied);
      let applied = self.apply_refetch_group(&mut order, &filtered, successors, may_finish, now, out);
      if applied {
        applied_issues = next_applied;
      }
      complete &= applied;
      if out.fatal.is_some() {
        break;
      }
    }
  }

  fn apply_refetch_group(
    &mut self,
    order: &mut crate::RefetchOrder,
    snapshot: &RepoSnapshot,
    successors: &BTreeSet<TaskKey>,
    may_finish: bool,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> bool {
    let repo = &snapshot.repo;
    let original = if snapshot.pull_requests.is_empty() {
      snapshot.issues.first().and_then(|i| order.issue_owner(i.number))
    } else {
      order.task.as_ref()
    };
    let Some((step, mut batch)) = self.prepare_observed(snapshot, original, successors, now, out) else {
      return false;
    };
    if !batch.issue_observations.iter().all(|fact| order.accepts_issue_owner(fact)) {
      return false;
    }
    let pr = snapshot.pull_requests.first().map(|p| p.number);
    let pr_task = pr.and_then(|n| self.applied_pr_owner(n, snapshot, &step, original));
    if pr.is_some() && order.task.is_some() && pr_task != order.task {
      return false;
    }
    let applied_pr = pr.zip(pr_task.as_ref());
    let refetch = self.covered_by(order, &batch.issue_observations, applied_pr);
    order.cover(&batch.issue_observations, applied_pr);
    if let Some(number) = unlinked_pr_number(order, snapshot, pr, &pr_task) {
      order.cover_unlinked_pr(number);
    }
    let wide = order.request.issues.is_empty() && order.request.pr.is_none();
    let done = may_finish && (wide || self.has_refetch_evidence(order, &batch.issue_observations));
    batch.refetch = refetch;
    if !done && (!order.covered_issues.is_empty() || order.covered_pr_task.is_some()) {
      batch.refetch.push(order.clone());
    }
    batch.refetch_done = done.then(|| order.delivery.clone());
    if self.commit_step(step, batch, out).is_none() {
      return false;
    }
    self.remember_pr_heads(repo, &snapshot.pull_requests);
    if let Some(task) = &order.task {
      self.malformed_fetches.remove(&(repo.clone(), task.clone()));
    }
    true
  }

  fn applied_pr_owner(
    &self,
    pr: PrNumber,
    snapshot: &RepoSnapshot,
    step: &crate::PreparedStep,
    original: Option<&crate::TaskUlid>,
  ) -> Option<crate::TaskUlid> {
    if let Some(key) = step.events().iter().find_map(|event| match event {
      | DomainEvent::PrLinked { task_key, pr_number } if *pr_number == pr => Some(*task_key),
      | _ => None,
    }) {
      return Some(crate::TaskUlid::from_key(key));
    }
    let before = self.pool(&snapshot.repo);
    let after = step.pools().first().or(before);
    owning_task(after, Some(pr), &[])
      .or_else(|| owning_task(before, Some(pr), &[]))
      .or_else(|| self.completed_refetch_owner(original, snapshot))
      .map(|t| crate::TaskUlid::from_key(t.key))
  }

  pub(super) fn prepare_observed(
    &mut self,
    snapshot: &RepoSnapshot,
    original: Option<&crate::TaskUlid>,
    successors: &BTreeSet<TaskKey>,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) -> Option<(crate::PreparedStep, CommitBatch)> {
    let repo = &snapshot.repo;
    let completed = self.completed_refetch_owner(original, snapshot);
    let completed_key = completed.map(|t| t.key);
    let commands = if let Some(task) = completed {
      if !matches_task_snapshot(task, snapshot) || self.has_successor_issue_owner(task.key, snapshot) {
        return None;
      }
      Vec::new()
    } else {
      self.refetch_commands(snapshot, successors, now)?
    };
    let step = match self.gateway.prepare_batch(commands, now) {
      | Ok(step) => step,
      | Err(error) => {
        self.reject_command(CommitBatch::default(), error, now, out);
        return None;
      },
    };
    if step.events().iter().any(|event| matches!(event, DomainEvent::ObservationIgnored { .. })) {
      return None;
    }
    let rows = self.render_effects(&step, super::outbox_rendering::RenderHints::default(), out)?;
    let before = self.pool(repo);
    let after = step.pools().first().or(before);
    let just_completed = step.events().iter().find_map(|event| match event {
      | DomainEvent::TaskStateChanged { task_key, to: TaskState::Completed, .. } => {
        after?.tasks.iter().find(|t| t.key == *task_key)
      },
      | _ => None,
    });
    let issue_observations: Vec<_> = snapshot
      .issues
      .iter()
      .map(|i| crate::IssueObservation {
        repo: repo.clone(),
        number: i.number,
        closed: i.closed,
        updated_at: i.updated_at,
        fetch_started_at: snapshot.fetch_started_at,
        task: owning_task(after, None, &[i.number])
          .or_else(|| just_completed.filter(|task| task.linked_issues.contains(&i.number)))
          .or_else(|| owning_task(before, None, &[i.number]))
          .map(|t| t.key)
          .or(completed_key)
          .map(crate::TaskUlid::from_key),
      })
      .collect();
    Some((step, CommitBatch { issue_observations, outbox: rows, ..CommitBatch::default() }))
  }

  fn refetch_commands(
    &mut self,
    snapshot: &RepoSnapshot,
    successors: &BTreeSet<TaskKey>,
    now: TimestampSecs,
  ) -> Option<Vec<GatewayCommand>> {
    let repo = &snapshot.repo;
    let settings = self.settings(repo)?;
    let grace = settings.issue_close_verify_grace_sec;
    let retry_policy = settings.retry.clone();
    let mut commands = Vec::new();
    if let Some(task) = owning_task(
      self.pool(repo),
      snapshot.pull_requests.first().map(|pr| pr.number),
      &snapshot.issues.iter().map(|i| i.number).collect::<Vec<_>>(),
    )
    .filter(|task| task.state == TaskState::AwaitingIssueClose)
    {
      if !successors.contains(&task.key) {
        if !matches_task_snapshot(task, snapshot) {
          return None;
        }
        match self.verified_closures(task, snapshot) {
          | Some(closed) => commands.push(GatewayCommand::task(
            repo.clone(),
            TaskCommand::VerifyMergedIssueClosures { task: task.key, closed_issues: closed, grace },
          )),
          | None if snapshot.issues.iter().any(|i| !i.closed) => {},
          | None => return None,
        }
      }
    } else {
      let fetch = Fetch { source: ObservationSource::GraphQlPoll, started_at: snapshot.fetch_started_at };
      for observation in snapshot_observations(self.pool(repo), &snapshot.issues, &snapshot.pull_requests, fetch) {
        if self.is_already_in_merge_queue(repo, &observation, snapshot.fetch_started_at) {
          continue;
        }
        let new_task_key = self.fresh_task_key(now).ok()?;
        commands.push(GatewayCommand::Observation {
          repo: repo.clone(),
          command: ObservationCommand::Apply { new_task_key, observation, retry_policy: retry_policy.clone(), grace },
        });
      }
    }
    for (task, excluded) in label_exclusions(self.pool(repo), &snapshot.issues) {
      let command = if excluded {
        TaskCommand::Exclude { task, by_label: true }
      } else {
        TaskCommand::Unexclude { task, by_label: true }
      };
      commands.push(GatewayCommand::task(repo.clone(), command));
    }
    Some(commands)
  }
  fn is_already_in_merge_queue(
    &self,
    repo: &RepoId,
    observation: &GitHubObservation,
    fetch_started_at: TimestampSecs,
  ) -> bool {
    let Some(pool) = self.pool(repo) else { return false };
    let pr_redundant = observation.observed_state == ObservedGitHubState::InMergeQueue;
    let issue_only = observation.pr_number.is_none();
    if !issue_only && !pr_redundant {
      return false;
    }
    pool.tasks.iter().any(|task| {
      Some(task.key) == observation.task_key
        && task.state == TaskState::InMergeQueue
        && task.blocked_by_issues == observation.blocked_by_issues
        && task.last_webhook_observed_at.is_none_or(|t| t <= fetch_started_at)
        && (issue_only
          || (task.pr_number == observation.pr_number
            && task.linked_issues == observation.linked_issues
            && task.last_github_updated_at.is_none_or(|t| observation.github_updated_at >= t)))
    })
  }

  fn verified_closures(&self, task: &worksteal_domain::Task, snapshot: &RepoSnapshot) -> Option<Vec<IssueNumber>> {
    let repo = &snapshot.repo;
    if !matches_task_snapshot(task, snapshot) {
      return None;
    }
    let mut closed = closed_issues(&snapshot.issues);
    for number in task.linked_issues.iter().filter(|n| !snapshot.issues.iter().any(|i| i.number == **n)) {
      let fact = self.issue_observations.get(&(repo.clone(), *number))?;
      if fact.task.as_ref().is_none_or(|id| id.to_key() != task.key)
        || task.pr_merged_at.is_some_and(|merged| fact.fetch_started_at < merged)
      {
        return None;
      }
      if fact.closed {
        closed.push(*number);
      }
    }
    Some(closed)
  }
}

fn applied_after(applied: &BTreeSet<IssueNumber>, group: &RepoSnapshot) -> BTreeSet<IssueNumber> {
  let mut next = applied.clone();
  next.extend(group.issues.iter().map(|i| i.number));
  next
}

fn has_remaining_groups(remaining: &[RepoSnapshot], applied: &BTreeSet<IssueNumber>) -> bool {
  remaining.iter().any(|g| !g.pull_requests.is_empty() || g.issues.iter().any(|i| !applied.contains(&i.number)))
}

fn unlinked_pr_number(
  order: &crate::RefetchOrder,
  snapshot: &RepoSnapshot,
  pr: Option<PrNumber>,
  pr_task: &Option<crate::TaskUlid>,
) -> Option<PrNumber> {
  pr.filter(|_| {
    pr_task.is_none()
      && order.task.is_none()
      && snapshot.pull_requests.first().is_some_and(|p| p.closing_issues.is_empty())
  })
}

fn matches_task_snapshot(task: &worksteal_domain::Task, snapshot: &RepoSnapshot) -> bool {
  snapshot.issues.iter().all(|issue| task.linked_issues.contains(&issue.number))
    && task.last_webhook_observed_at.is_none_or(|at| snapshot.fetch_started_at >= at)
    && snapshot
      .pull_requests
      .iter()
      .all(|pr| Some(pr.number) == task.pr_number && task.last_github_updated_at.is_none_or(|at| pr.updated_at >= at))
}
