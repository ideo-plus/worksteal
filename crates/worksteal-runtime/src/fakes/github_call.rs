//! `FakeGitHub` の呼び出し記録。

use crate::{RepoId, TaskSnapshotRequest};

/// `FakeGitHub` が受けた呼び出し。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHubCall {
  /// `fetch_repo_snapshot`。
  RepoSnapshot(RepoId),
  /// `fetch_task_snapshot`。
  TaskSnapshot(TaskSnapshotRequest),
}
