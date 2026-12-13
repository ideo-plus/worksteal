//! `doctor` が読み取り専用で確かめる DB のメタ情報。

/// スキーマ指紋の一致を確かめた DB の、Run の記録と未完了の起動命令・未処理の停止の数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMeta {
  /// `scheduler_meta.orca_run_id`（未記録は `None`）。
  pub orca_run_id: Option<String>,
  /// 配送を始めた未完了（`in_flight`・`failed_retry`）の起動命令（`SpawnWorker`・`ResumeWorker`）の行数。
  pub open_launches: u64,
  /// 旧担当の dispatch が分からない未処理（`pending`・`in_flight`・`failed_retry`）の停止の行数。
  pub open_interrupts: u64,
  /// 受け入れで旧 Run の担当を特定済みで、まだ終わっていない停止（dispatch と元の Run を持つ未処理の停止）の行数。
  pub identified_stops: u64,
}
