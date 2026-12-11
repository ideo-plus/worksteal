//! `doctor` が読み取り専用で確かめる DB のメタ情報。

/// スキーマ指紋の一致を確かめた DB の、Run の記録と未完了の起動命令の数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMeta {
  /// `scheduler_meta.orca_run_id`（未記録は `None`）。
  pub orca_run_id: Option<String>,
  /// 未完了（`pending`・`in_flight`・`failed_retry`）の起動命令（`SpawnWorker`・`ResumeWorker`）の行数。
  pub open_launches: u64,
}
