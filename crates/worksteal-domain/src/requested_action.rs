//! 権限境界判定器への要求操作入力。

use crate::RestrictedAction;

/// 自動実行可否を判定する対象操作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestedAction {
  /// ワーカー起動または続行・リカバリ指示。
  SpawnOrResumeWorker,
  /// 通常ブランチ上の作業。
  NormalBranchWork,
  /// 通常 PR の作成・更新。
  NormalPrUpdate,
  /// 通常キューへの再投入。
  RequeueTask,
  /// 禁止操作 5 領域のいずれか。
  Restricted(RestrictedAction),
}
