//! GitHub の同期と観測の写し。
//!
//! - Issue の閉鎖・依存の追加・ラベルは、リポジトリのスナップショット（ポーリング）として流す。スナップショットに
//!   載せるのは、Rust の稼働中のタスク（完了・閉じ確認待ちを除く）が持つ Issue だけ（Quint は Issue から自動で
//!   タスクを作らないので、持ち主のいない Issue を載せると Rust だけにタスクが増える）。
//! - 閉じ確認待ちのタスクの確認は、Quint が完了にしたとき（`syncGitHubCloseIssue`）と `checkIssueCloseGrace` の
//!   ときだけ、そのタスクの即時リコンシリエーションとして流す（Rust は確認のたびに猶予を判定するので、Quint が
//!   警告しない時点で確認を流さない）。
//! - `observeGitHub` は、ポーリングなら PR を含む即時リコンシリエーション、そうでなければ Merge Queue の Webhook。
//!   `ObsPrOpen` は Quint で観測の順序（比べない項目）しか変えないので入力を送らない。古い・重複した観測も同じ。

use worksteal_domain::{EjectionReason, ObservedGitHubState, TaskState};
use worksteal_runtime::{
  ControlReply, IssueSnapshot, ObservationInput, PullRequestSnapshot, RepoSnapshot, RuntimeInput, TaskSnapshot,
  WebhookDelivery, WebhookEvent,
};

use crate::action_call::ActionCall;
use crate::action_driver::ActionDriver;
use crate::applied::Applied;
use crate::harness_world::rust_time;
use crate::key_map::KeyMap;
use crate::observation_kind::ObservationKind;
use crate::quint_github::QuintGitHub;
use crate::undecidable::Undecidable;

/// Quint の Issue は 1〜6。
const ISSUES: [u64; 6] = [1, 2, 3, 4, 5, 6];

impl ActionDriver<'_> {
  fn github(&self) -> &QuintGitHub {
    &self.post.unwrap_or(self.pre).github
  }

  fn issue_snapshot(&self, issue: u64) -> Result<IssueSnapshot, String> {
    let github = self.github();
    Ok(IssueSnapshot {
      number: KeyMap::issue(issue)?,
      closed: github.closed_issues.contains(&issue),
      is_bug: github.bug_issues.contains(&issue),
      excluded_by_label: self.mirror.labelled.contains(&issue),
      parent: None,
      blocked_by: github.open_blockers_of(issue).into_iter().map(KeyMap::issue).collect::<Result<_, _>>()?,
      updated_at: rust_time(self.pre.now),
    })
  }

  fn issue_snapshots(&self, issues: &[u64]) -> Result<Vec<IssueSnapshot>, String> {
    issues.iter().map(|i| self.issue_snapshot(*i)).collect()
  }

  /// `FakeGitHub` を Quint の GitHub の状態とハーネスの PR の写しにそろえる（Webhook の後の取り直しが読む）。
  pub fn refresh_github(&mut self) -> Result<(), String> {
    for repo in [1, 2] {
      let mut pull_requests = Vec::new();
      for task in self.pre.tasks.values().filter(|t| t.repo == repo) {
        let Some(pr) = task.pr_number else { continue };
        pull_requests.push(PullRequestSnapshot {
          number: KeyMap::pr(pr)?,
          closing_issues: task.linked_issues.iter().map(|i| KeyMap::issue(*i)).collect::<Result<_, _>>()?,
          state: self.mirror.pr_states.get(&pr).copied().unwrap_or(ObservedGitHubState::Open),
          updated_at: rust_time(self.pre.now),
        });
      }
      let snapshot = RepoSnapshot {
        repo: KeyMap::repo(repo)?,
        fetch_started_at: rust_time(self.pre.now),
        issues: self.issue_snapshots(&ISSUES)?,
        pull_requests,
      };
      self.world.github.put_repo(snapshot);
    }
    Ok(())
  }

  /// リポジトリのスナップショットを流す（稼働中のタスクの Issue だけ）。
  pub fn sync_repo(&mut self, repo: u64) -> Result<Vec<ControlReply>, String> {
    let rust_repo = KeyMap::repo(repo)?;
    let mut issues: Vec<u64> = self
      .world
      .pool(&rust_repo)
      .map(|pool| {
        pool
          .tasks
          .iter()
          .filter(|t| !matches!(t.state, TaskState::Completed | TaskState::AwaitingIssueClose))
          .flat_map(|t| t.linked_issues.iter().map(|i| i.get()))
          .collect()
      })
      .unwrap_or_default();
    issues.sort_unstable();
    issues.dedup();
    let snapshot = RepoSnapshot {
      repo: rust_repo,
      fetch_started_at: rust_time(self.pre.now),
      issues: self.issue_snapshots(&issues)?,
      pull_requests: Vec::new(),
    };
    self.send(RuntimeInput::Observation(ObservationInput::RepoSnapshotFetched(snapshot)))
  }

  /// `syncGitHubCloseIssue`・`syncGitHubAddBlocker`。
  pub fn sync_github(&mut self, call: &ActionCall) -> Result<Applied, String> {
    let mut replies = self.sync_repo(1)?;
    replies.extend(self.sync_repo(2)?);
    if let (ActionCall::SyncGitHubCloseIssue(_), Some(post)) = (call, self.post) {
      let completed: Vec<u64> = self
        .pre
        .tasks
        .values()
        .filter(|t| t.state == TaskState::AwaitingIssueClose)
        .filter(|t| post.tasks.get(&t.key).is_some_and(|n| n.state == TaskState::Completed))
        .map(|t| t.key)
        .collect();
      for key in completed {
        replies.extend(self.verify_closures(key)?);
      }
    }
    Ok(Applied::Sent(replies))
  }

  /// 閉じ確認待ちのタスクの Issue を取り直した結果を流す。
  fn verify_closures(&mut self, key: u64) -> Result<Vec<ControlReply>, String> {
    let (repo, task) = self.rust_task(key)?;
    let issues = self.issue_snapshots(&self.pre.task(key)?.linked_issues)?;
    let snapshot = TaskSnapshot { fetch_started_at: rust_time(self.pre.now), issues, pull_request: None };
    self.send(RuntimeInput::Observation(ObservationInput::TaskSnapshotFetched { repo, task: Some(task), snapshot }))
  }

  /// `checkIssueCloseGrace`。
  pub fn check_close_grace(&mut self, key: u64) -> Result<Applied, String> {
    self.verify_closures(key).map(Applied::Sent)
  }

  /// PR を含む即時リコンシリエーション（ポーリング）を流す。
  pub fn inject_pr_observation(
    &mut self,
    key: u64,
    pr: u64,
    state: ObservedGitHubState,
  ) -> Result<Vec<ControlReply>, String> {
    let (repo, task) = self.rust_task(key)?;
    let linked = self.pre.task(key)?.linked_issues.clone();
    let pull_request = PullRequestSnapshot {
      number: KeyMap::pr(pr)?,
      closing_issues: linked.iter().map(|i| KeyMap::issue(*i)).collect::<Result<_, _>>()?,
      state,
      updated_at: rust_time(self.pre.now),
    };
    let snapshot = TaskSnapshot {
      fetch_started_at: rust_time(self.pre.now),
      issues: self.issue_snapshots(&linked)?,
      pull_request: Some(pull_request),
    };
    self.send(RuntimeInput::Observation(ObservationInput::TaskSnapshotFetched { repo, task: Some(task), snapshot }))
  }

  /// `observeGitHub`。
  pub fn observe(&mut self, key: u64, kind: Option<ObservationKind>, is_poll: bool) -> Result<Applied, String> {
    let before = self.pre.task(key)?;
    let after = self.post.map(|post| post.task(key)).transpose()?;
    let applied = after.is_some_and(|after| after.last_obs_seq != before.last_obs_seq);
    let Some(kind) = kind else {
      return Ok(if after.is_none_or(|after| after.state == before.state) {
        Applied::Sent(Vec::new())
      } else {
        Applied::Skipped(Undecidable::ObsKindAmbiguous)
      });
    };
    let state = match kind {
      | _ if !applied => return Ok(Applied::Sent(Vec::new())),
      | ObservationKind::Open => return Ok(Applied::Sent(Vec::new())),
      | ObservationKind::InMergeQueue => ObservedGitHubState::InMergeQueue,
      | ObservationKind::DroppedFromMq => ObservedGitHubState::Ejected(EjectionReason::CiFailed),
      | ObservationKind::Merged => ObservedGitHubState::Merged,
    };
    let Some(pr) = self.world.task(key).and_then(|(_, t)| t.pr_number).map(|pr| pr.get()) else {
      return Ok(Applied::Skipped(Undecidable::MergedWithoutPr));
    };
    self.mirror.pr_states.insert(pr, state);
    self.refresh_github()?;
    let replies = if is_poll { self.inject_pr_observation(key, pr, state)? } else { self.webhook(key, pr, state)? };
    if kind == ObservationKind::DroppedFromMq
      && self.world.task(key).is_some_and(|(_, t)| t.state == TaskState::Cooldown)
    {
      self.mirror.held.insert(key);
    }
    Ok(Applied::Sent(replies))
  }

  fn webhook(&mut self, key: u64, pr: u64, state: ObservedGitHubState) -> Result<Vec<ControlReply>, String> {
    let (repo, _) = self.rust_task(key)?;
    self.mirror.webhook_seq += 1;
    let delivery = WebhookDelivery {
      delivery_id_hash: self.mirror.webhook_seq,
      received_at: rust_time(self.pre.now),
      event: WebhookEvent::MergeQueue { repo, pr: KeyMap::pr(pr)?, state, at: rust_time(self.pre.now) },
    };
    self.send(RuntimeInput::Observation(ObservationInput::WebhookReceived(delivery)))
  }
}
