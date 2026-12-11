//! GitHub の観測：ポーリングのスナップショット、即時リコンシリエーション、Webhook（N1）。

use serde_json::json;
use worksteal_domain::{
  GitHubObservation, IssueNumber, ObservationSource, ObservedGitHubState, PrNumber, TaskState, TimestampSecs,
};

use super::observation_mapping::{Fetch, closed_issues, label_exclusions, owning_task, snapshot_observations};
use super::{CommitSink, ObservationInput, PortRequest, RuntimeCore, RuntimeOutputs};
use crate::{
  AuditRecord, CommitBatch, GatewayCommand, ObservationCommand, RepoId, TaskCommand, TaskSnapshot, TaskSnapshotRequest,
  TaskUlid, WebhookDelivery, WebhookEvent,
};

impl<S: CommitSink> RuntimeCore<S> {
  pub(super) fn on_observation(&mut self, input: ObservationInput, now: TimestampSecs, out: &mut RuntimeOutputs) {
    match input {
      | ObservationInput::RepoSnapshotFetched(snapshot) => {
        let fetch = Fetch { source: ObservationSource::GraphQlPoll, started_at: snapshot.fetch_started_at };
        let observations =
          snapshot_observations(self.pool(&snapshot.repo), &snapshot.issues, &snapshot.pull_requests, fetch);
        self.apply_observations(&snapshot.repo, observations, now, out);
        self.sync_label_exclusions(&snapshot.repo, &snapshot.issues, now, out);
      },
      | ObservationInput::TaskSnapshotFetched { repo, task, snapshot } => {
        self.on_task_snapshot(&repo, task, &snapshot, now, out)
      },
      | ObservationInput::WebhookReceived(delivery) => self.on_webhook(delivery, now, out),
      | ObservationInput::FetchFailed { repo, error } => {
        let audit = AuditRecord {
          event_type: "GitHubFetchFailed",
          repo: Some(repo),
          task: None,
          epoch: None,
          summary: json!({ "kind": format!("{:?}", error.kind()) }),
        };
        self.record_side(CommitBatch { audits: vec![audit], ..CommitBatch::default() }, now, out);
      },
    }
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
  /// 同じ `delivery_id_hash` の 2 回目以降は捨てて数える。
  fn on_webhook(&mut self, delivery: WebhookDelivery, now: TimestampSecs, out: &mut RuntimeOutputs) {
    if self.webhooks.contains(&delivery.delivery_id_hash) {
      self.counters.duplicate_webhooks = self.counters.duplicate_webhooks.saturating_add(1);
      return;
    }
    let mark =
      CommitBatch { webhook: Some((delivery.delivery_id_hash, delivery.received_at)), ..CommitBatch::default() };
    match delivery.event {
      | WebhookEvent::MergeQueue { repo, pr, state, .. } => self.on_merge_queue(&repo, pr, state, mark, now, out),
      | WebhookEvent::Reconcile { repo, pr, issues } => {
        if self.record_side(mark, now, out) {
          self.request_reconcile(&repo, pr, &issues, out);
        }
      },
      | WebhookEvent::Ignored => {
        self.record_side(mark, now, out);
      },
    }
  }

  /// 時刻はループの `now` を使う（ペイロードの `at` は GitHub 側の更新時刻で、冷却や猶予の起点にしない）。
  fn on_merge_queue(
    &mut self,
    repo: &RepoId,
    pr: PrNumber,
    state: ObservedGitHubState,
    mark: CommitBatch,
    now: TimestampSecs,
    out: &mut RuntimeOutputs,
  ) {
    let Some(retry_policy) = self.settings(repo).map(|settings| settings.retry.clone()) else {
      self.record_side(mark, now, out);
      return;
    };
    let command = match state {
      | ObservedGitHubState::InMergeQueue => ObservationCommand::MergeQueueEntered { pr },
      | ObservedGitHubState::Ejected(reason) => ObservationCommand::MergeQueueEjected { pr, reason, retry_policy },
      | ObservedGitHubState::Merged => ObservationCommand::MergeQueueMerged { pr, closed_issues: Vec::new() },
      | ObservedGitHubState::Open => {
        if self.record_side(mark, now, out) {
          self.request_reconcile(repo, Some(pr), &[], out);
        }
        return;
      },
    };
    let applied = self.apply_command_with(GatewayCommand::Observation { repo: repo.clone(), command }, mark, now, out);
    if applied.is_some() && state == ObservedGitHubState::Merged {
      self.request_reconcile(repo, Some(pr), &[], out);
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
    out.requests.push(PortRequest::FetchTaskSnapshot {
      task: task.map(|t| TaskUlid::from_key(t.key)),
      request: TaskSnapshotRequest {
        repo: repo.clone(),
        issues: wanted,
        pr: pr.or_else(|| task.and_then(|t| t.pr_number)),
      },
    });
  }
}
