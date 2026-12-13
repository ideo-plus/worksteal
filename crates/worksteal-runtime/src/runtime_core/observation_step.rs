//! GitHub の観測：ポーリングのスナップショット、即時リコンシリエーション、Webhook（N1）。

use std::cmp::Ordering;

use serde_json::json;
use worksteal_domain::{
  DomainError, GitHubObservation, IssueNumber, ObservationSource, ObservedGitHubState, PrNumber, TaskState,
  TimestampSecs,
};

use super::observation_mapping::owning_task;
use super::outbox_rendering::notice;
use super::{CommitSink, ObservationInput, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::outbox::snapshot_unavailable_key;
use crate::{
  AuditRecord, CommitBatch, GatewayCommand, GatewayError, LieutenantNotice, ObservationCommand, OutboxPayload,
  OutboxRecord, PortError, PortErrorKind, PullRequestSnapshot, RepoId, TaskSnapshotRequest, TaskUlid, WebhookDelivery,
  WebhookEvent,
};

/// Merge Queue の Webhook の中身。
struct MergeQueueEvent {
  pr: PrNumber,
  state: ObservedGitHubState,
  at: TimestampSecs,
}

/// タスクの取り直しの `Malformed` を続けて許す回数。
const MALFORMED_FETCH_LIMIT: u32 = 3;

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn on_observation(&mut self, input: ObservationInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | ObservationInput::Refetched { delivery, generation, received_seq, result, closed_unmerged_pr } => {
        self.on_refetched((delivery, generation, received_seq), (result, closed_unmerged_pr), now, out)
      },
      | ObservationInput::RepoSnapshotFetched(snapshot) => {
        let seen: Vec<_> = snapshot.pull_requests.iter().map(|pr| pr.number).collect();
        self.pr_heads.retain(|(repo, pr), _| repo != &snapshot.repo || seen.contains(pr));
        self.remember_pr_heads(&snapshot.repo, &snapshot.pull_requests);
        self.apply_poll(snapshot, now, out);
      },
      | ObservationInput::TaskSnapshotFetched { repo, task, snapshot } => {
        if let Some(task) = &task {
          self.malformed_fetches.remove(&(repo.clone(), task.clone()));
        }
        self.remember_pr_heads(&repo, snapshot.pull_request.as_slice());
        self.apply_poll(
          crate::RepoSnapshot {
            repo,
            issues: snapshot.issues,
            pull_requests: snapshot.pull_request.into_iter().collect(),
            fetch_started_at: snapshot.fetch_started_at,
          },
          now,
          out,
        );
      },
      | ObservationInput::WebhookReceived(delivery) => self.on_webhook(delivery, now, out),
      | ObservationInput::FetchFailed { repo, task, error } => self.on_fetch_failed(repo, task, &error, now, out),
    }
  }

  /// 取得の失敗を監査する。タスクの取り直しが `Malformed` で `MALFORMED_FETCH_LIMIT` 回続いたら（REV30-002）、
  /// PR が紐付いたマージ前のタスクは PR だけを 1 回取り直してマージを確かめ、それ以外（閉じ確認待ちを含む）は
  /// 担当 Orca Bot へ 1 回知らせる。上限に達したタスクは閉じ確認の取り直し（`IssueCloseSweep`）から外す。
  pub(super) fn on_fetch_failed(
    &mut self,
    repo: RepoId,
    task: Option<TaskUlid>,
    error: &PortError,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let audit = AuditRecord {
      event_type: "GitHubFetchFailed",
      repo: Some(repo.clone()),
      task: task.clone(),
      epoch: None,
      summary: json!({ "kind": format!("{:?}", error.kind()) }),
    };
    let mut batch = CommitBatch { audits: vec![audit], ..CommitBatch::default() };
    let mut fallback = None;
    if let Some(task) = task.filter(|_| error.kind() == PortErrorKind::Malformed) {
      let failures = self.malformed_fetches.entry((repo.clone(), task.clone())).or_insert(0);
      *failures = failures.saturating_add(1);
      let failures = *failures;
      let current = self.pool(&repo).and_then(|pool| pool.tasks.iter().find(|t| t.key == task.to_key()));
      let pr = current.filter(|t| t.state != TaskState::AwaitingIssueClose).and_then(|t| t.pr_number);
      match (failures.cmp(&MALFORMED_FETCH_LIMIT), pr) {
        | (Ordering::Equal, Some(pr)) => {
          fallback = Some(PortRequest::FetchTaskSnapshot {
            task: Some(task),
            request: TaskSnapshotRequest { repo: repo.clone(), issues: Vec::new(), pr: Some(pr) },
          });
        },
        | (Ordering::Equal, None) | (Ordering::Greater, Some(_)) => {
          batch.outbox.extend(self.snapshot_unavailable(&repo, task, failures, error.detail()));
        },
        | _ => {},
      }
    }
    if self.record_side(batch, now, out)
      && let Some(fallback) = fallback
    {
      Self::request(out, fallback);
    }
  }

  /// 取り直しをあきらめたタスクの通知（キーはタスクごとに 1 つなので、数え直しても重ならない）。
  fn snapshot_unavailable(&self, repo: &RepoId, task: TaskUlid, failures: u32, detail: &str) -> Option<OutboxRecord> {
    let settings = self.settings(repo)?;
    let key = snapshot_unavailable_key(repo, &task).ok()?;
    let body = LieutenantNotice::SnapshotUnavailable { task, failures, detail: detail.to_string() };
    Some(OutboxRecord::pending(key.clone(), repo.clone(), OutboxPayload::Notice(notice(&key, repo, settings, body))))
  }

  /// 取り直しの `Malformed` が上限まで続いたタスクか（閉じ確認の取り直しから外す）。
  pub(super) fn fetch_given_up(&self, repo: &RepoId, task: &TaskUlid) -> bool {
    self.malformed_fetches.get(&(repo.clone(), task.clone())).is_some_and(|n| *n >= MALFORMED_FETCH_LIMIT)
  }

  /// REV31-004：観測した PR の head ブランチ名を覚える（DB には書かない。再起動後は次の観測まで不明として扱う）。
  pub(super) fn remember_pr_heads(&mut self, repo: &RepoId, pull_requests: &[PullRequestSnapshot]) {
    for pr in pull_requests {
      let slot = (repo.clone(), pr.number);
      match &pr.head_ref_name {
        | Some(head) => {
          self.pr_heads.insert(slot, head.clone());
        },
        | None => {
          self.pr_heads.remove(&slot);
        },
      }
    }
  }

  /// N1：`MergeQueue` は直接適用、`Reconcile` は対象タスクを取り直し、`Ignored` は処理済みの記録だけ。
  /// 同じ `delivery_id_hash` の 2 回目以降は捨てて数える。設定にないリポジトリの Webhook は GitHub を呼ばず、
  /// 処理済みの記録と監査行を 1 つのトランザクションで書いて捨てる（REV30-008）。
  fn on_webhook(&mut self, delivery: WebhookDelivery, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let key = crate::WebhookKey::received(delivery.delivery_id_hash, &delivery.event);
    if self.webhooks.contains_key(&key) {
      self.counters.duplicate_webhooks = self.counters.duplicate_webhooks.saturating_add(1);
      return;
    }
    if !matches!(delivery.event, WebhookEvent::Ignored) {
      self.counters.accepted_webhooks = self.counters.accepted_webhooks.saturating_add(1);
    }
    let mark = CommitBatch { webhook: Some((key, delivery.received_at)), ..CommitBatch::default() };
    match delivery.event {
      | WebhookEvent::MergeQueue { repo, pr, state, at } => {
        self.on_merge_queue(repo, MergeQueueEvent { pr, state, at }, mark, now, out);
      },
      | WebhookEvent::Reconcile { repo, pr, issues } => {
        if self.settings(&repo).is_none() {
          self.drop_unknown_repo(repo, mark, now, out);
        } else {
          self.queue_refetch(mark, &repo, pr, &issues, now, out);
        }
      },
      | WebhookEvent::Ignored => {
        self.counters.ignored_webhooks = self.counters.ignored_webhooks.saturating_add(1);
        self.record_side(mark, now, out);
      },
    }
  }

  fn drop_unknown_repo(&mut self, repo: RepoId, mut mark: CommitBatch, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let delivery = mark.webhook.as_ref().map(|(key, _)| format!("{:016x}", key.hash));
    mark.audits.push(AuditRecord {
      event_type: "WebhookUnknownRepo",
      repo: Some(repo),
      task: None,
      epoch: None,
      summary: json!({ "delivery": delivery }),
    });
    self.record_side(mark, now, out);
  }

  /// Merge Queue の遷移は、PR を持つタスクへの `GitHubObservation`（`source = Webhook`）として共通の観測経路で
  /// 適用する。順序はペイロードの `at`（`github_updated_at`）で、Webhook の受信の障壁
  /// （`last_webhook_observed_at`）はループの `now`（`fetch_started_at`）で記録し、冷却や猶予の起点もループの `now`
  /// にする。紐付く Issue と依存はタスクの値をそのまま渡す（部分データで上書きしない）。
  fn on_merge_queue(
    &mut self,
    repo: RepoId,
    event: MergeQueueEvent,
    mark: CommitBatch,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let Some(settings) = self.settings(&repo) else {
      return self.drop_unknown_repo(repo, mark, now, out);
    };
    let (retry_policy, grace) = (settings.retry.clone(), settings.issue_close_verify_grace_sec);
    if event.state == ObservedGitHubState::Open {
      self.queue_refetch(mark, &repo, Some(event.pr), &[], now, out);
      return;
    }
    let Some(task) = owning_task(self.pool(&repo), Some(event.pr), &[]) else {
      return self.reject_command(mark, GatewayError::Rejected(DomainError::TaskNotFound), now, out);
    };
    let observation = GitHubObservation {
      source: ObservationSource::Webhook,
      task_key: Some(task.key),
      linked_issues: task.linked_issues.clone(),
      parent_issue: None,
      base_priority: None,
      blocked_by_issues: task.blocked_by_issues.clone(),
      closed_issues: Vec::new(),
      pr_number: Some(event.pr),
      fetch_started_at: now,
      github_updated_at: event.at,
      delivery_id_hash: mark.webhook.as_ref().map(|(key, _)| key.hash),
      observed_state: event.state,
    };
    let task_key = task.key;
    let mut mark = mark;
    let delivery = if event.state == ObservedGitHubState::Merged && !observation.linked_issues.is_empty() {
      self.add_refetch(&mut mark, &repo, Some(event.pr), &[], now, true)
    } else {
      None
    };
    let command = ObservationCommand::Apply { new_task_key: task_key, observation, retry_policy, grace };
    let applied =
      self.apply_command_with(GatewayCommand::Observation { repo: repo.clone(), command }, mark, None, now, out);
    if applied.is_some()
      && let Some(delivery) = delivery
    {
      self.issue_fetch(delivery, now, out);
    }
  }

  /// 部分データの Webhook の後、対象タスクの全 Issue と PR を取り直す。
  pub(super) fn add_refetch(
    &self,
    batch: &mut CommitBatch,
    repo: &RepoId,
    pr: Option<PrNumber>,
    issues: &[IssueNumber],
    now: TimestampSecs,
    issues_only: bool,
  ) -> Option<crate::WebhookKey> {
    let task = owning_task(self.pool(repo), pr, issues);
    let mut wanted: Vec<IssueNumber> = issues.to_vec();
    if let Some(task) = task.filter(|_| pr.is_some()) {
      wanted.extend(task.linked_issues.iter().copied());
    }
    wanted.sort_unstable();
    wanted.dedup();
    let request = TaskSnapshotRequest { repo: repo.clone(), issues: wanted, pr: if issues_only { None } else { pr } };
    let delivery = batch.webhook.as_ref()?.0.clone();
    let generation = self.refetch.values().map(|o| o.generation).max().unwrap_or(0).saturating_add(1);
    batch.refetch.extend(self.refetch.values().filter(|o| o.overlaps(&request)).cloned().map(|mut o| {
      let repo_wide = request.pr.is_none() && request.issues.is_empty();
      for (n, (floor, _)) in o.request.issues.iter().zip(&mut o.issue_required_at) {
        if repo_wide || request.issues.contains(n) {
          *floor = (*floor).max(now);
        }
      }
      o.covered_issues.retain(|n| !repo_wide && !request.issues.contains(n));
      if repo_wide || (request.pr.is_some() && request.pr == o.request.pr) {
        o.covered_pr_task = None;
      }
      o.generation = generation;
      o.required_at = o.required_at.max(now);
      o
    }));
    batch.refetch.push(crate::RefetchOrder {
      received_seq: generation,
      issue_required_at: vec![(now, TimestampSecs::new(0)); request.issues.len()],
      covered_issues: Vec::new(),
      reassigned_issues: Vec::new(),
      covered_pr_task: None,
      issue_owners: request
        .issues
        .iter()
        .map(|n| owning_task(self.pool(repo), None, &[*n]).map(|t| TaskUlid::from_key(t.key)))
        .collect(),
      delivery: delivery.clone(),
      generation,
      required_at: now,
      task: task.map(|t| TaskUlid::from_key(t.key)),
      request,
    });
    Some(delivery)
  }

  /// 複数所有 PR を持つ Issue-only 配送について、各 PR の独立した永続再取得義務を同一取引へ積む。
  pub(super) fn add_multi_pr_refetches(
    &self,
    batch: &mut CommitBatch,
    repo: &RepoId,
    parent: &crate::WebhookKey,
    issues: &[IssueNumber],
    now: TimestampSecs,
  ) -> Vec<crate::WebhookKey> {
    let Some(pool) = self.pool(repo) else { return Vec::new() };
    let mut linked_prs = std::collections::BTreeMap::new();
    for n in issues {
      if let Some(task) = owning_task(Some(pool), None, &[*n])
        && task.state != worksteal_domain::TaskState::AwaitingIssueClose
        && let Some(pr) = task.pr_number
      {
        linked_prs.entry(pr).or_insert_with(|| (TaskUlid::from_key(task.key), task.linked_issues.clone()));
      }
    }
    if linked_prs.len() <= 1 {
      return Vec::new();
    }
    let mut next_gen =
      batch.refetch.iter().map(|o| o.generation).chain(self.refetch.values().map(|o| o.generation)).max().unwrap_or(0);
    let mut derived_keys = Vec::with_capacity(linked_prs.len());
    for (pr_num, (task_ulid, mut task_issues)) in linked_prs {
      let derived = crate::WebhookKey::derived_pr(repo.clone(), parent.hash, pr_num);
      if self.refetch.contains_key(&derived) || batch.refetch.iter().any(|o| o.delivery == derived) {
        continue;
      }
      next_gen = next_gen.saturating_add(1);
      task_issues.sort_unstable();
      task_issues.dedup();
      let request = TaskSnapshotRequest { repo: repo.clone(), issues: task_issues, pr: Some(pr_num) };
      self.bump_overlapping_refetches(batch, &request, next_gen, now);
      batch.extra_webhooks.push((derived.clone(), now));
      batch.refetch.push(crate::RefetchOrder {
        received_seq: next_gen,
        issue_required_at: vec![(now, TimestampSecs::new(0)); request.issues.len()],
        covered_issues: Vec::new(),
        reassigned_issues: Vec::new(),
        covered_pr_task: None,
        issue_owners: request
          .issues
          .iter()
          .map(|n| owning_task(Some(pool), None, &[*n]).map(|t| TaskUlid::from_key(t.key)))
          .collect(),
        delivery: derived.clone(),
        generation: next_gen,
        required_at: now,
        task: Some(task_ulid),
        request,
      });
      derived_keys.push(derived);
    }
    derived_keys
  }

  fn bump_overlapping_refetches(
    &self,
    batch: &mut CommitBatch,
    request: &TaskSnapshotRequest,
    generation: u64,
    now: TimestampSecs,
  ) {
    for existing in self.refetch.values().filter(|o| o.overlaps(request)) {
      if let Some(target) = batch.refetch.iter_mut().find(|o| o.delivery == existing.delivery) {
        apply_overlap_bump(target, request, generation, now);
      } else {
        let mut copy = existing.clone();
        apply_overlap_bump(&mut copy, request, generation, now);
        batch.refetch.push(copy);
      }
    }
  }
}

fn apply_overlap_bump(
  target: &mut crate::RefetchOrder,
  request: &TaskSnapshotRequest,
  generation: u64,
  now: TimestampSecs,
) {
  for (n, (floor, _)) in target.request.issues.iter().zip(&mut target.issue_required_at) {
    if request.issues.contains(n) {
      *floor = (*floor).max(now);
    }
  }
  target.covered_issues.retain(|n| !request.issues.contains(n));
  if request.pr.is_some() && request.pr == target.request.pr {
    target.covered_pr_task = None;
  }
  target.generation = generation;
  target.required_at = target.required_at.max(now);
}
