//! GitHub の観測：ポーリングのスナップショット、即時リコンシリエーション、Webhook（N1）。

use std::cmp::Ordering;

use serde_json::json;
use worksteal_domain::{
  DomainError, GitHubObservation, IssueNumber, ObservationSource, ObservedGitHubState, PrNumber, TaskState,
  TimestampSecs,
};

use super::observation_mapping::{Fetch, closed_issues, label_exclusions, owning_task, snapshot_observations};
use super::outbox_rendering::notice;
use super::{CommitSink, ObservationInput, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::outbox::snapshot_unavailable_key;
use crate::{
  AuditRecord, CommitBatch, GatewayCommand, GatewayError, LieutenantNotice, ObservationCommand, OutboxPayload,
  OutboxRecord, PortError, PortErrorKind, PullRequestSnapshot, RepoId, TaskCommand, TaskSnapshot, TaskSnapshotRequest,
  TaskUlid, WebhookDelivery, WebhookEvent,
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
      | ObservationInput::RepoSnapshotFetched(snapshot) => {
        let seen: Vec<_> = snapshot.pull_requests.iter().map(|pr| pr.number).collect();
        self.pr_heads.retain(|(repo, pr), _| repo != &snapshot.repo || seen.contains(pr));
        self.remember_pr_heads(&snapshot.repo, &snapshot.pull_requests);
        let fetch = Fetch { source: ObservationSource::GraphQlPoll, started_at: snapshot.fetch_started_at };
        let observations =
          snapshot_observations(self.pool(&snapshot.repo), &snapshot.issues, &snapshot.pull_requests, fetch);
        self.apply_observations(&snapshot.repo, observations, now, out);
        self.sync_label_exclusions(&snapshot.repo, &snapshot.issues, now, out);
      },
      | ObservationInput::TaskSnapshotFetched { repo, task, snapshot } => {
        if let Some(task) = &task {
          self.malformed_fetches.remove(&(repo.clone(), task.clone()));
        }
        self.remember_pr_heads(&repo, snapshot.pull_request.as_slice());
        self.on_task_snapshot(&repo, task, &snapshot, now, out)
      },
      | ObservationInput::WebhookReceived(delivery) => self.on_webhook(delivery, now, out),
      | ObservationInput::FetchFailed { repo, task, error } => self.on_fetch_failed(repo, task, &error, now, out),
    }
  }

  /// 取得の失敗を監査する。タスクの取り直しが `Malformed` で `MALFORMED_FETCH_LIMIT` 回続いたら（REV30-002）、
  /// PR が紐付いたマージ前のタスクは PR だけを 1 回取り直してマージを確かめ、それ以外（閉じ確認待ちを含む）は
  /// 担当 Orca Bot へ 1 回知らせる。上限に達したタスクは閉じ確認の取り直し（`IssueCloseSweep`）から外す。
  fn on_fetch_failed(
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

  /// 取り直した 1 タスク：閉じ確認待ちなら閉じた Issue で `verify_merged_issue_closures`、それ以外は観測として適用する。
  fn on_task_snapshot(
    &mut self,
    repo: &RepoId,
    task: Option<TaskUlid>,
    snapshot: &TaskSnapshot,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let awaiting = task.as_ref().and_then(|task| {
      let key = task.to_key();
      self.pool(repo)?.tasks.iter().find(|t| t.key == key && t.state == TaskState::AwaitingIssueClose).map(|t| t.key)
    });
    if let Some(key) = awaiting {
      let Some(grace) = self.settings(repo).map(|settings| settings.issue_close_verify_grace_sec) else { return };
      let command =
        TaskCommand::VerifyMergedIssueClosures { task: key, closed_issues: closed_issues(&snapshot.issues), grace };
      self.apply_command(GatewayCommand::task(repo.clone(), command), now, out);
      return;
    }
    let fetch = Fetch { source: ObservationSource::GraphQlPoll, started_at: snapshot.fetch_started_at };
    let pull_requests: Vec<_> = snapshot.pull_request.iter().cloned().collect();
    let observations = snapshot_observations(self.pool(repo), &snapshot.issues, &pull_requests, fetch);
    self.apply_observations(repo, observations, now, out);
    self.sync_label_exclusions(repo, &snapshot.issues, now, out);
  }

  /// REV31-004：観測した PR の head ブランチ名を覚える（DB には書かない。再起動後は次の観測まで不明として扱う）。
  fn remember_pr_heads(&mut self, repo: &RepoId, pull_requests: &[PullRequestSnapshot]) {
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

  /// 除外ラベルの付け外しを既存タスクへ反映する。
  fn sync_label_exclusions(
    &mut self,
    repo: &RepoId,
    issues: &[crate::IssueSnapshot],
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    for (task, excluded) in label_exclusions(self.pool(repo), issues) {
      if out.fatal.is_some() {
        return;
      }
      let command = if excluded {
        TaskCommand::Exclude { task, by_label: true }
      } else {
        TaskCommand::Unexclude { task, by_label: true }
      };
      self.apply_command(GatewayCommand::task(repo.clone(), command), now, out);
    }
  }

  fn apply_observations(
    &mut self,
    repo: &RepoId,
    observations: Vec<GitHubObservation>,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let Some(settings) = self.settings(repo) else { return };
    let (retry_policy, grace) = (settings.retry.clone(), settings.issue_close_verify_grace_sec);
    for observation in observations {
      if out.fatal.is_some() {
        return;
      }
      let Ok(new_task_key) = self.fresh_task_key(now) else { return };
      let command = ObservationCommand::Apply { new_task_key, observation, retry_policy: retry_policy.clone(), grace };
      self.apply_command(GatewayCommand::Observation { repo: repo.clone(), command }, now, out);
    }
  }

  /// N1：`MergeQueue` は直接適用、`Reconcile` は対象タスクを取り直し、`Ignored` は処理済みの記録だけ。
  /// 同じ `delivery_id_hash` の 2 回目以降は捨てて数える。設定にないリポジトリの Webhook は GitHub を呼ばず、
  /// 処理済みの記録と監査行を 1 つのトランザクションで書いて捨てる（REV30-008）。
  fn on_webhook(&mut self, delivery: WebhookDelivery, now: TimestampSecs, out: &mut RuntimeOutputs) {
    if self.webhooks.contains_key(&delivery.delivery_id_hash) {
      self.counters.duplicate_webhooks = self.counters.duplicate_webhooks.saturating_add(1);
      return;
    }
    if !matches!(delivery.event, WebhookEvent::Ignored) {
      self.counters.accepted_webhooks = self.counters.accepted_webhooks.saturating_add(1);
    }
    let mark =
      CommitBatch { webhook: Some((delivery.delivery_id_hash, delivery.received_at)), ..CommitBatch::default() };
    match delivery.event {
      | WebhookEvent::MergeQueue { repo, pr, state, at } => {
        self.on_merge_queue(repo, MergeQueueEvent { pr, state, at }, mark, now, out);
      },
      | WebhookEvent::Reconcile { repo, pr, issues } => {
        if self.settings(&repo).is_none() {
          self.drop_unknown_repo(repo, mark, now, out);
        } else if self.record_side(mark, now, out) {
          self.request_reconcile(&repo, pr, &issues, out);
        }
      },
      | WebhookEvent::Ignored => {
        self.counters.ignored_webhooks = self.counters.ignored_webhooks.saturating_add(1);
        self.record_side(mark, now, out);
      },
    }
  }

  fn drop_unknown_repo(&mut self, repo: RepoId, mut mark: CommitBatch, now: TimestampSecs, out: &mut RuntimeOutputs) {
    let delivery = mark.webhook.map(|(hash, _)| format!("{hash:016x}"));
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
      if self.record_side(mark, now, out) {
        self.request_reconcile(&repo, Some(event.pr), &[], out);
      }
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
      delivery_id_hash: mark.webhook.map(|(hash, _)| hash),
      observed_state: event.state,
    };
    let command = ObservationCommand::Apply { new_task_key: task.key, observation, retry_policy, grace };
    let applied =
      self.apply_command_with(GatewayCommand::Observation { repo: repo.clone(), command }, mark, None, now, out);
    if applied.is_some() && event.state == ObservedGitHubState::Merged {
      self.request_reconcile(&repo, Some(event.pr), &[], out);
    }
  }

  /// 部分データの Webhook の後、対象タスクの全 Issue と PR を取り直す。
  fn request_reconcile(&self, repo: &RepoId, pr: Option<PrNumber>, issues: &[IssueNumber], out: &mut RuntimeOutputs) {
    let task = owning_task(self.pool(repo), pr, issues);
    let mut wanted: Vec<IssueNumber> = issues.to_vec();
    if let Some(task) = task {
      wanted.extend(task.linked_issues.iter().copied());
    }
    wanted.sort_unstable();
    wanted.dedup();
    let request =
      TaskSnapshotRequest { repo: repo.clone(), issues: wanted, pr: pr.or_else(|| task.and_then(|t| t.pr_number)) };
    Self::request(out, PortRequest::FetchTaskSnapshot { task: task.map(|t| TaskUlid::from_key(t.key)), request });
  }
}
