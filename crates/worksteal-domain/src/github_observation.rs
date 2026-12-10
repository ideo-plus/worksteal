//! Webhook と定期 GraphQL ポーリングを統一する GitHub 観測データ。

use alloc::vec::Vec;

use crate::{IssueNumber, ObservationSource, ObservedGitHubState, PrNumber, PriorityTier, TaskKey, TimestampSecs};

/// 冪等な `apply_github_observation` 遷移関数へ渡す正規化済み観測レコード。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubObservation {
  /// 観測経路（Webhook または GraphQL ポーリング）。
  pub source: ObservationSource,
  /// 既存タスクに紐付く場合は `Some(TaskKey)`、新規タスク候補の場合は `None`。
  pub task_key: Option<TaskKey>,
  /// タスクに紐付く Issue 集合（関数内部で昇順・重複除去正規化される）。
  pub linked_issues: Vec<IssueNumber>,
  /// 親 Issue がある場合の任意参照。
  pub parent_issue: Option<IssueNumber>,
  /// `linked_issues` 全体から集約された最高ベース優先度（任意）。
  pub base_priority: Option<PriorityTier>,
  /// 未解決の `blocked by` 依存 Issue 集合（タスク内包含は自動除外される）。
  pub blocked_by_issues: Vec<IssueNumber>,
  /// GitHub 上で `CLOSED` と確認された Issue 集合。
  pub closed_issues: Vec<IssueNumber>,
  /// 関連 PR 番号（1 タスク＝0..1 PR）。
  pub pr_number: Option<PrNumber>,
  /// 取得開始時刻（古い GraphQL スナップショットの破棄判定に用いる）。
  pub fetch_started_at: TimestampSecs,
  /// GitHub 側の更新時刻（同一秒衝突時は状態順位で単調適用する）。
  pub github_updated_at: TimestampSecs,
  /// Webhook 配信 ID のハッシュ（重複排除追跡用の任意値）。
  pub delivery_id_hash: Option<u64>,
  /// 観測された PR / Merge Queue 状態。
  pub observed_state: ObservedGitHubState,
}
