//! GitHub の観測口。

use super::{PortError, RepoSnapshot, TaskSnapshot, TaskSnapshotRequest};
use crate::RepoId;

/// GitHub の状態を DTO として読む。`GitHubObservation` への変換は核が行う。
pub trait GitHubPort {
  /// リポジトリ単位の定期スナップショット。
  fn fetch_repo_snapshot(&mut self, repo: &RepoId) -> Result<RepoSnapshot, PortError>;
  /// 1 タスクの全 linked issue と PR を集めた即時リコンシリエーション。
  fn fetch_task_snapshot(&mut self, request: &TaskSnapshotRequest) -> Result<TaskSnapshot, PortError>;
  /// GraphQL のレート制限の残り（全系統の最小値）。観測していなければ `None`。
  fn rate_limit_remaining(&self) -> Option<u64> {
    None
  }
}
