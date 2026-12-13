//! GitHub の観測の入力。

use crate::{PortError, RepoId, RepoSnapshot, TaskSnapshot, TaskUlid, WebhookDelivery};

/// ポーラー・即時リコンシリエーション・Webhook からの観測。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservationInput {
  /// 永続義務を発行したときの世代に対応する結果。
  Refetched {
    delivery: crate::WebhookKey,
    generation: u64,
    received_seq: u64,
    result: Result<RepoSnapshot, PortError>,
    closed_unmerged_pr: Option<crate::ClosedPullRequest>,
  },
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
  /// 取得に失敗した（監査する。タスクの取り直しの `Malformed` が続けば取り直しを止めて担当 Orca Bot へ知らせる）。
  FetchFailed {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 取り直しの対象タスク（リポジトリ単位の取得や未知の Issue なら `None`）。
    task: Option<TaskUlid>,
    /// 失敗。
    error: PortError,
  },
}
