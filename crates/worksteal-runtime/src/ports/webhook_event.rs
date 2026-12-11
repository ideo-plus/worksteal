//! 検証済みの Webhook から読み取った出来事。

use worksteal_domain::{IssueNumber, ObservedGitHubState, PrNumber, TimestampSecs};

use crate::RepoId;

/// Webhook の出来事。Webhook のペイロードは完全なスナップショットにならないため、
/// Merge Queue の遷移以外は「取り直しの要求」だけを運び、部分データで既存の観測を上書きしない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookEvent {
  /// Merge Queue の遷移。核は Merge Queue の遷移へ直接写し、順序と冪等性はドメインが判定する。
  MergeQueue {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象 PR。
    pr: PrNumber,
    /// 観測した状態。
    state: ObservedGitHubState,
    /// ペイロードの `updated_at`（受信時刻ではない）。
    at: TimestampSecs,
  },
  /// 部分データ。核は該当タスクのスナップショットを取り直す。
  Reconcile {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 関係する PR。
    pr: Option<PrNumber>,
    /// 関係する Issue。
    issues: Vec<IssueNumber>,
  },
  /// 重複排除の記録だけに使う。
  Ignored,
}
