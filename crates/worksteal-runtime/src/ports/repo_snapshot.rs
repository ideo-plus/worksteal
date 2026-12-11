//! リポジトリ単位の定期スナップショット。

use worksteal_domain::TimestampSecs;

use super::{IssueSnapshot, PullRequestSnapshot};
use crate::RepoId;

/// 1 リポジトリの開いた Issue と PR。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSnapshot {
  /// 対象リポジトリ。
  pub repo: RepoId,
  /// 取得を始めた時刻（観測の新旧の比較に使う）。
  pub fetch_started_at: TimestampSecs,
  /// Issue。
  pub issues: Vec<IssueSnapshot>,
  /// PR。
  pub pull_requests: Vec<PullRequestSnapshot>,
}
