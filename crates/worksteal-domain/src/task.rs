//! 1 タスク対複数 Issue・1 タスク対 0..1 PR の統一タスクエンティティ。

use alloc::vec::Vec;

use crate::issue_set::{filter_internal_blockers, normalize_issue_list};
use crate::{
  IssueNumber, Lease, ObservedGitHubState, PrNumber, PriorityTier, RetryTracker, TaskKey, TaskState, TimestampSecs,
};

/// ULID サロゲートキーで一意管理される純粋ドメインタスク。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
  /// 128 bit ULID の純粋整数キー。
  pub key: TaskKey,
  /// 重複なし・昇順正規化済みの紐付き Issue 集合（0 件以上）。
  pub linked_issues: Vec<IssueNumber>,
  /// 親 Issue がある場合の任意参照。
  pub parent_issue: Option<IssueNumber>,
  /// 付け替えで置き換えられた直前の PR 番号（遅延到着した旧 PR の観測を破棄する）。
  ///
  /// 抽出後の Lean 構造体で `pr_number` フィールドが型名前空間 `pr_number` を隠さないよう、`pr_number` より前に置く。
  pub replaced_pr_number: Option<PrNumber>,
  /// 紐付く PR 番号（1 タスク＝0..1 PR）。
  pub pr_number: Option<PrNumber>,
  /// 重複なし・昇順正規化済みの未解決外部 `blocked by` 依存 Issue 集合。
  pub blocked_by_issues: Vec<IssueNumber>,
  /// 現在のライフサイクル主状態。
  pub state: TaskState,
  /// ベース優先度（マージキュー脱落・滞留 PR 昇格を含む）。
  pub priority: PriorityTier,
  /// ローカル明示操作による優先度上書き。
  pub override_priority: Option<PriorityTier>,
  /// ローカル明示操作（`exclude`）による一時除外フラグ。
  pub excluded_locally: bool,
  /// GitHub ラベル（`exclude_labels`）による一時除外フラグ。
  pub excluded_by_label: bool,
  /// 関連 PR の最終活動時刻（滞留 PR 昇格判定に用いる）。
  pub pr_updated_at: Option<TimestampSecs>,
  /// PR マージを観測したローカル `Clock` 基準時刻（`AwaitingIssueClose` 猶予判定用）。
  pub pr_merged_at: Option<TimestampSecs>,
  /// マージ後 Issue 閉じ漏れ通知を発行済みか。
  pub unclosed_issue_notified: bool,
  /// `Assigned` 中の有効リース（`state == Assigned` と同値）。
  pub active_lease: Option<Lease>,
  /// 連続失敗・スティール回数と `Cooldown` 解除時刻。
  pub retry: RetryTracker,
  /// 最後に Webhook 観測を適用した時刻（古い GraphQL スナップショット破棄用）。
  pub last_webhook_observed_at: Option<TimestampSecs>,
  /// 最後に適用した GitHub 側の更新時刻。
  pub last_github_updated_at: Option<TimestampSecs>,
  /// `last_github_updated_at` 時点で最後に適用した GitHub 観測状態（同一秒内の順位比較・脱落再送の冪等吸収用）。
  pub last_observed_github_state: Option<ObservedGitHubState>,
}

impl Task {
  /// 初期状態（外部依存空なら `Queued`、非空なら `Blocked`）のタスクを構築する。
  ///
  /// `linked_issues` は昇順正規化し、`blocked_by_issues` は自己依存（`linked_issues` 内包含）を除外して正規化してから
  /// 初期状態を決定する。
  pub fn new(
    key: TaskKey,
    raw_linked_issues: &[IssueNumber],
    parent_issue: Option<IssueNumber>,
    raw_blocked_by_issues: &[IssueNumber],
    priority: PriorityTier,
  ) -> Self {
    let linked_issues = normalize_issue_list(raw_linked_issues);
    let blocked_by_issues = filter_internal_blockers(&linked_issues, raw_blocked_by_issues);
    let state = if blocked_by_issues.is_empty() { TaskState::Queued } else { TaskState::Blocked };
    Self {
      key,
      linked_issues,
      parent_issue,
      pr_number: None,
      blocked_by_issues,
      state,
      priority,
      override_priority: None,
      excluded_locally: false,
      excluded_by_label: false,
      pr_updated_at: None,
      pr_merged_at: None,
      unclosed_issue_notified: false,
      active_lease: None,
      retry: RetryTracker::new(),
      last_webhook_observed_at: None,
      last_github_updated_at: None,
      last_observed_github_state: None,
      replaced_pr_number: None,
    }
  }

  /// 一時除外フラグのいずれかが有効かを返す。
  pub const fn is_excluded(&self) -> bool {
    self.excluded_locally || self.excluded_by_label
  }

  /// 完了していないアクティブタスクかを返す。
  pub const fn is_active(&self) -> bool {
    !matches!(self.state, TaskState::Completed)
  }

  /// スケジューリング・スティーリングによる新規割当が可能かを返す。
  pub fn is_schedulable(&self) -> bool {
    self.state == TaskState::Queued && !self.is_excluded() && self.blocked_by_issues.is_empty()
  }

  /// 上書き優先度および上位リカバリ Tier を加味した実効優先度を返す。
  pub const fn effective_priority(&self) -> PriorityTier {
    if matches!(self.priority, PriorityTier::MergeQueueRecovery | PriorityTier::StalePrRecovery) {
      return match self.override_priority {
        | Some(ov) => self.priority.higher(ov),
        | None => self.priority,
      };
    }
    match self.override_priority {
      | Some(ov) => ov,
      | None => self.priority,
    }
  }
}
