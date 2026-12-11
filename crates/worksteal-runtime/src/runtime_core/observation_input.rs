//! GitHub の観測の入力。

use crate::{PortError, RepoId, RepoSnapshot, TaskSnapshot, TaskUlid, WebhookDelivery};

/// ポーラー・即時リコンシリエーション・Webhook からの観測。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservationInput {
  /// リポジトリ単位の定期スナップショット。
  RepoSnapshotFetched(RepoSnapshot),
  /// 1 タスク分の即時リコンシリエーション。
  TaskSnapshotFetched {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク（未知の Issue の取り直しなら `None`）。
    task: Option<TaskUlid>,
    /// 取得結果。
    snapshot: TaskSnapshot,
  },
  /// 署名検証を通った Webhook。
  WebhookReceived(WebhookDelivery),
  /// 取得に失敗した（監査だけ。状態は変えない）。
  FetchFailed {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 失敗。
    error: PortError,
  },
}
