//! GitHub の同期と観測の写し。
//!
//! - Issue の閉鎖・依存の追加・ラベルは、リポジトリのスナップショット（ポーリング）として流す。スナップショットに
//!   載せるのは、Rust の稼働中のタスク（完了・閉じ確認待ちを除く）が持つ Issue だけ（Quint は Issue から自動で
//!   タスクを作らないので、持ち主のいない Issue を載せると Rust だけにタスクが増える）。
//! - 閉じ確認待ちのタスクの確認は、そのタスクの即時リコンシリエーションとして流す。`syncGitHubCloseIssue` では
//!   閉じた Issue を持つ閉じ確認待ちのタスクのうち、Quint が完了にしたもの、猶予の期限の前のもの（一部だけ閉じた
//!   取り直しで Rust も完了にしないことを確かめる）、警告済みのものに流す。期限を過ぎて未警告のものには流さない
//!   （Rust は確認のたびに猶予を判定して警告するが、Quint の警告は `checkIssueCloseGrace` だけ）。
//!   `checkIssueCloseGrace` では常に流す。
//! - `observeGitHub` は、ポーリングなら PR を含む即時リコンシリエーション、そうでなければ Merge Queue の Webhook。
//!   `ObsPrOpen` は GitHub 上の PR の今の状態を、Quint が捨てる古い・重複した観測はその観測の状態を、そのまま送る。

use worksteal_domain::{EjectionReason, ObservedGitHubState, TaskState, TimestampSecs};
use worksteal_runtime::{
  ControlReply, IssueSnapshot, ObservationInput, PullRequestSnapshot, RepoSnapshot, RuntimeInput, TaskSnapshot,
  WebhookDelivery, WebhookEvent, delivery_id_hash,
};

use crate::action_call::ActionCall;
use crate::action_driver::ActionDriver;
use crate::applied::Applied;
use crate::harness_world::rust_time;
use crate::key_map::KeyMap;
use crate::observation_kind::ObservationKind;
use crate::quint_github::QuintGitHub;
use crate::quint_state::QuintState;
use crate::quint_task::QuintTask;
use crate::undecidable::Undecidable;

/// Quint の Issue は 1〜6。
const ISSUES: [u64; 6] = [1, 2, 3, 4, 5, 6];
/// Quint の `issue_close_verify_grace_sec`。
const ISSUE_CLOSE_GRACE: i128 = 120;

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
          head_ref_name: None,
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
    if let (ActionCall::SyncGitHubCloseIssue(issue), Some(post)) = (call, self.post) {
      let now = i128::from(self.pre.now);
      let verified: Vec<u64> = self
        .pre
        .tasks
        .values()
        .filter(|t| t.state == TaskState::AwaitingIssueClose && t.linked_issues.contains(issue))
        .filter(|t| {
          post.tasks.get(&t.key).is_some_and(|n| n.state == TaskState::Completed)
            || t.issue_close_warned
            || t.merged_at.is_none_or(|merged| now - merged < ISSUE_CLOSE_GRACE)
        })
        .map(|t| t.key)
        .collect();
      for key in verified {
        replies.extend(self.verify_closures(key)?);
      }
    }
    Ok(Applied::Sent(replies))
  }

  /// 閉じ確認待ちのタスクの Issue を取り直した結果を流す。
  fn verify_closures(&mut self, key: u64) -> Result<Vec<ControlReply>, String> {
    let (repo, task) = self.rust_task(key)?;
    let issues = self.issue_snapshots(&self.pre.task(key)?.linked_issues)?;
    let snapshot =
      TaskSnapshot { fetch_started_at: rust_time(self.pre.now), issues, pull_request: None, closed_unmerged_pr: None };
    self.send(RuntimeInput::Observation(ObservationInput::TaskSnapshotFetched { repo, task: Some(task), snapshot }))
  }

  /// `checkIssueCloseGrace`。
  pub fn check_close_grace(&mut self, key: u64) -> Result<Applied, String> {
    self.verify_closures(key).map(Applied::Sent)
  }

  /// PR を含む即時リコンシリエーション（ポーリング）を、取得開始と PR の更新を `now` にして流す。
  pub fn inject_pr_observation(
    &mut self,
    key: u64,
    pr: u64,
    state: ObservedGitHubState,
  ) -> Result<Vec<ControlReply>, String> {
    let now = rust_time(self.pre.now);
    self.inject_pr_snapshot(key, pr, state, Stamp { fetched_at: now, updated_at: now })
  }

  fn inject_pr_snapshot(
    &mut self,
    key: u64,
    pr: u64,
    state: ObservedGitHubState,
    stamp: Stamp,
  ) -> Result<Vec<ControlReply>, String> {
    let (repo, task) = self.rust_task(key)?;
    let linked = self.pre.task(key)?.linked_issues.clone();
    let pull_request = PullRequestSnapshot {
      number: KeyMap::pr(pr)?,
      closing_issues: linked.iter().map(|i| KeyMap::issue(*i)).collect::<Result<_, _>>()?,
      state,
      updated_at: stamp.updated_at,
      head_ref_name: None,
    };
    let snapshot = TaskSnapshot {
      fetch_started_at: stamp.fetched_at,
      issues: self.issue_snapshots(&linked)?,
      pull_request: Some(pull_request),
      closed_unmerged_pr: None,
    };
    self.send(RuntimeInput::Observation(ObservationInput::TaskSnapshotFetched { repo, task: Some(task), snapshot }))
  }

  /// `observeGitHub`。Quint が捨てる観測（古い `obs_seq`・重複した `webhook_id`・Webhook より古いポーリング）も Rust へ
  /// 送り、Rust も状態を変えないことを比べる（`Ignored` の一致）。PR を持たないタスクの観測は Rust に入力がない。
  pub fn observe(&mut self, key: u64, kind: Option<ObservationKind>, delivery: Delivery) -> Result<Applied, String> {
    let before = self.pre.task(key)?;
    let ignored = delivery.ignored_by(self.pre, before);
    let Some(kind) = kind else {
      let unchanged = self.post.map(|post| post.task(key)).transpose()?.is_none_or(|after| after.state == before.state);
      return Ok(if unchanged { Applied::Sent(Vec::new()) } else { Applied::Skipped(Undecidable::ObsKindAmbiguous) });
    };
    let Some(pr) = self.world.task(key).and_then(|(_, t)| t.pr_number).map(|pr| pr.get()) else {
      return Ok(Applied::Skipped(if ignored || kind == ObservationKind::Open {
        Undecidable::ObservationWithoutPr
      } else {
        Undecidable::MergedWithoutPr
      }));
    };
    let current = self.mirror.pr_states.get(&pr).copied().unwrap_or(ObservedGitHubState::Open);
    let state = match kind {
      | ObservationKind::Open => current,
      | ObservationKind::InMergeQueue => ObservedGitHubState::InMergeQueue,
      | ObservationKind::DroppedFromMq => ObservedGitHubState::Ejected(EjectionReason::CiFailed),
      | ObservationKind::Merged => ObservedGitHubState::Merged,
    };
    if !ignored {
      self.mirror.pr_states.insert(pr, state);
      self.refresh_github()?;
    }
    let updated_at = self.updated_at(key, &delivery, before.last_obs_seq)?;
    let replies = if delivery.is_poll {
      let Some(fetched_at) = self.poll_fetched_at(key, &delivery, before) else {
        return Ok(Applied::Skipped(Undecidable::StalePollWithoutRustWebhook));
      };
      self.inject_pr_snapshot(key, pr, state, Stamp { fetched_at, updated_at })?
    } else {
      match self.webhook(key, pr, state, updated_at, &delivery, ignored)? {
        | Applied::Sent(replies) => replies,
        | other => return Ok(other),
      }
    };
    if !ignored
      && kind == ObservationKind::DroppedFromMq
      && self.world.task(key).is_some_and(|(_, t)| t.state == TaskState::Cooldown)
    {
      self.mirror.held.insert(key);
    }
    Ok(Applied::Sent(replies))
  }

  /// ポーリングの取得開始時刻。Rust は Webhook の受信時刻（`last_webhook_observed_at`）より前に取得を始めた
  /// ポーリングを捨て、Quint は Webhook の `obs_time` より古いポーリングを捨てる。Quint の大小（等しければ受け付ける）を
  /// Rust の受信時刻との大小に写す。Quint が捨てるのに Rust に Webhook の時刻がなければ `None`（写せない）。
  fn poll_fetched_at(&self, key: u64, delivery: &Delivery, task: &QuintTask) -> Option<TimestampSecs> {
    let fetched_at = rust_time(delivery.obs_time);
    let webhook_at = self.world.task(key).and_then(|(_, t)| t.last_webhook_observed_at);
    if i128::from(delivery.obs_time) < task.last_webhook_observed_at {
      webhook_at.map(|at| fetched_at.min(TimestampSecs::new(at.get().saturating_sub(1))))
    } else {
      Some(webhook_at.map_or(fetched_at, |at| fetched_at.max(at)))
    }
  }

  /// D5：観測の `updated_at` を `obs_seq` から作る。新しい観測は Rust の観測の基準時刻（`last_github_updated_at`）より
  /// 後（同じ時刻なら 1 秒後）、Quint で古い（`obs_seq <= last_obs_seq`）観測はその差だけ基準時刻より前にする。
  fn updated_at(&self, key: u64, delivery: &Delivery, last_seq: i128) -> Result<TimestampSecs, String> {
    let watermark = self.world.task(key).and_then(|(_, t)| t.last_github_updated_at);
    let now = rust_time(self.pre.now);
    let seq = i128::from(delivery.seq);
    if seq > last_seq {
      return Ok(watermark.map_or(now, |w| now.max(TimestampSecs::new(w.get() + 1))));
    }
    let watermark = watermark.ok_or_else(|| format!("stale observation of task {key} without a Rust watermark"))?;
    let back = u64::try_from(last_seq - seq + 1).map_err(|e| e.to_string())?;
    Ok(TimestampSecs::new(watermark.get().saturating_sub(back)))
  }

  /// Merge Queue の Webhook を送る。Quint で処理済みの `webhook_id` は同じ `delivery_id_hash` で再送し、Rust が重複として
  /// 捨てて数えることも確かめる（数えなければ不一致）。最初の配送を送っていない処理済みの `webhook_id` は判定不能。
  /// Quint が受け付けた `webhook_id` だけを対応表に残す。
  fn webhook(
    &mut self,
    key: u64,
    pr: u64,
    state: ObservedGitHubState,
    at: TimestampSecs,
    delivery: &Delivery,
    ignored: bool,
  ) -> Result<Applied, String> {
    let duplicate = self.pre.processed_webhook_ids.contains(&delivery.wh_id);
    let hash = match self.mirror.deliveries.get(&delivery.wh_id) {
      | Some(hash) if duplicate => *hash,
      | _ if duplicate => return Ok(Applied::Skipped(Undecidable::UnsentDuplicateWebhook)),
      | _ => {
        self.mirror.delivery_count += 1;
        delivery_id_hash(&format!("mbt-delivery-{}", self.mirror.delivery_count))
      },
    };
    let (repo, _) = self.rust_task(key)?;
    let counted = self.world.core()?.view().counters().duplicate_webhooks;
    let event = WebhookEvent::MergeQueue { repo, pr: KeyMap::pr(pr)?, state, at };
    let input = WebhookDelivery { delivery_id_hash: hash, received_at: rust_time(self.pre.now), event };
    let replies = self.send(RuntimeInput::Observation(ObservationInput::WebhookReceived(input)))?;
    if duplicate && self.world.core()?.view().counters().duplicate_webhooks != counted + 1 {
      return Ok(Applied::Mismatch(format!("duplicate webhook {} was not dropped", delivery.wh_id)));
    }
    if !ignored {
      self.mirror.deliveries.insert(delivery.wh_id, hash);
    }
    Ok(Applied::Sent(replies))
  }
}

/// `observeGitHub` の `obs_seq`・`obs_time`・`webhook_id`・`is_graphql_poll`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delivery {
  /// `obs_seq`。
  pub seq: u64,
  /// `obs_time`（Quint の時刻）。
  pub obs_time: u64,
  /// `webhook_id`。
  pub wh_id: u64,
  /// GraphQL のポーリングか（偽なら Webhook）。
  pub is_poll: bool,
}

impl Delivery {
  /// Quint の `observeGitHub` がこの観測を捨てるか（`stalePoll`・`dupWebhook`・`staleSeq`）。
  fn ignored_by(&self, pre: &QuintState, task: &QuintTask) -> bool {
    let stale_poll = self.is_poll && i128::from(self.obs_time) < task.last_webhook_observed_at;
    let duplicate = !self.is_poll && pre.processed_webhook_ids.contains(&self.wh_id);
    stale_poll || duplicate || i128::from(self.seq) <= task.last_obs_seq
  }
}

/// ポーリングの取得開始時刻と PR の更新時刻。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
  /// 取得開始時刻。
  pub fetched_at: TimestampSecs,
  /// PR の更新時刻。
  pub updated_at: TimestampSecs,
}
