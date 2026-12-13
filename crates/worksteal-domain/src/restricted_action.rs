//! 無条件で `Escalated` へ倒すべき禁止操作 5 領域。

/// 自動実行を禁止し担当 Orca Bot・オーナーへエスカレーションする操作領域。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestrictedAction {
  /// `git push --force` および履歴破壊を伴うブランチ削除。
  ForcePush,
  /// ブランチ保護設定の変更または解除。
  BranchProtectionChange,
  /// 設計承認。
  DesignApproval,
  /// CI ワークフロー変更承認。
  CiWorkflowChangeApproval,
  /// 外部リポジトリに対する操作。
  ExternalRepoOperation,
}
