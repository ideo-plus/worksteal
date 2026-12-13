//! タスクのライフサイクル主状態。

/// タスクの状態機械を表す列挙型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
  /// 未解決の外部 `blocked by` 依存が残存しており着手不可。
  Blocked,
  /// すべての外部依存が解決済みで割当待ち。
  Queued,
  /// ワーカーへ割当済み（有効な `Lease` を保持）。
  Assigned,
  /// 関連 PR が GitHub Merge Queue へ投入済み（ワーカーリース解放済み）。
  InMergeQueue,
  /// PR マージ後に `linked_issues` 全件の `CLOSED` 反映を待機中。
  AwaitingIssueClose,
  /// 失敗・脱落後のバックオフ待機中。
  Cooldown,
  /// 全条件を満たして完了済み。
  Completed,
  /// 自動介入を停止し担当 Orca Bot へエスカレーション済み。
  Escalated,
}
