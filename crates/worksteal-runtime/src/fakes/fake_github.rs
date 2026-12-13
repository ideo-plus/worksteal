//! 台本どおりに答える GitHub。

use std::collections::{BTreeMap, VecDeque};

use worksteal_domain::{IssueNumber, ObservedGitHubState, PrNumber, TimestampSecs};

use super::GitHubCall;
use crate::{GitHubPort, PortError, RepoId, RepoSnapshot, TaskSnapshot, TaskSnapshotRequest};

/// リポジトリごとのスナップショットを保持して答える GitHub。未登録のリポジトリは空のスナップショットを返す。
#[derive(Debug, Default)]
pub struct FakeGitHub {
  repos: BTreeMap<RepoId, RepoSnapshot>,
  closed_unmerged: BTreeMap<(RepoId, PrNumber), TimestampSecs>,
  failures: VecDeque<PortError>,
  calls: Vec<GitHubCall>,
}

impl FakeGitHub {
  /// 空の GitHub を作る。
  pub fn new() -> Self {
    Self::default()
  }

  /// リポジトリのスナップショットを置き換える。
  pub fn put_repo(&mut self, snapshot: RepoSnapshot) {
    self.repos.insert(snapshot.repo.clone(), snapshot);
  }

  /// Issue を閉じる。該当がなければ何もしない。
  pub fn close_issue(&mut self, repo: &RepoId, issue: IssueNumber) {
    if let Some(found) = self.repo_mut(repo).issues.iter_mut().find(|i| i.number == issue) {
      found.closed = true;
    }
  }

  /// Issue に塞ぐ Issue を足す。該当がなければ何もしない。
  pub fn add_blocker(&mut self, repo: &RepoId, issue: IssueNumber, blocker: IssueNumber) {
    if let Some(found) = self.repo_mut(repo).issues.iter_mut().find(|i| i.number == issue)
      && !found.blocked_by.contains(&blocker)
    {
      found.blocked_by.push(blocker);
    }
  }

  /// PR の状態と更新時刻を変える。該当がなければ何もしない。
  pub fn set_pr_state(&mut self, repo: &RepoId, pr: PrNumber, state: ObservedGitHubState, at: TimestampSecs) {
    if let Some(found) = self.repo_mut(repo).pull_requests.iter_mut().find(|p| p.number == pr) {
      found.state = state;
      found.updated_at = at;
    }
  }

  /// PR を未マージで閉じた状態として記録する（スナップショットから外し、確認済み閉鎖として返す）。
  pub fn close_pr_unmerged(&mut self, repo: &RepoId, pr: PrNumber, at: TimestampSecs) {
    self.repo_mut(repo).pull_requests.retain(|p| p.number != pr);
    self.closed_unmerged.insert((repo.clone(), pr), at);
  }

  /// 次の呼び出し 1 回を `error` で失敗させる（積んだ順に消費する）。
  pub fn fail_next(&mut self, error: PortError) {
    self.failures.push_back(error);
  }

  /// 呼び出し記録。
  pub fn calls(&self) -> &[GitHubCall] {
    &self.calls
  }

  fn repo_mut(&mut self, repo: &RepoId) -> &mut RepoSnapshot {
    self.repos.entry(repo.clone()).or_insert_with(|| empty_snapshot(repo))
  }

  fn snapshot(&self, repo: &RepoId) -> RepoSnapshot {
    self.repos.get(repo).cloned().unwrap_or_else(|| empty_snapshot(repo))
  }
}

fn empty_snapshot(repo: &RepoId) -> RepoSnapshot {
  RepoSnapshot {
    repo: repo.clone(),
    fetch_started_at: TimestampSecs::new(0),
    issues: Vec::new(),
    pull_requests: Vec::new(),
  }
}

impl GitHubPort for FakeGitHub {
  fn fetch_repo_snapshot(&mut self, repo: &RepoId) -> Result<RepoSnapshot, PortError> {
    self.calls.push(GitHubCall::RepoSnapshot(repo.clone()));
    if let Some(error) = self.failures.pop_front() {
      return Err(error);
    }
    Ok(self.snapshot(repo))
  }

  fn fetch_task_snapshot(&mut self, request: &TaskSnapshotRequest) -> Result<TaskSnapshot, PortError> {
    self.calls.push(GitHubCall::TaskSnapshot(request.clone()));
    if let Some(error) = self.failures.pop_front() {
      return Err(error);
    }
    let snapshot = self.snapshot(&request.repo);
    let issues = snapshot.issues.into_iter().filter(|i| request.issues.contains(&i.number)).collect();
    let pull_request = snapshot.pull_requests.into_iter().find(|p| Some(p.number) == request.pr);
    let closed_unmerged_pr = request.pr.filter(|_| pull_request.is_none()).and_then(|number| {
      self
        .closed_unmerged
        .get(&(request.repo.clone(), number))
        .copied()
        .map(|updated_at| crate::ClosedPullRequest { number, updated_at })
    });
    Ok(TaskSnapshot { fetch_started_at: snapshot.fetch_started_at, issues, pull_request, closed_unmerged_pr })
  }
}
