//! `acknowledge-orca-run` が `dead_letter` にした起動命令 1 行（REV47-001）。

/// 前の Run で配送を始めたまま残っていた起動命令。表示用の値だけを持つ（ペイロード・パスは持たない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcknowledgedLaunch {
  /// 対象リポジトリ（`owner/name`）。
  pub repo: Option<String>,
  /// 対象タスクの ULID。
  pub task: Option<String>,
  /// 起動命令の世代。
  pub epoch: Option<u64>,
  /// `SpawnWorker` か `ResumeWorker`。
  pub effect_type: String,
  /// 移す前の状態（`in_flight` か `failed_retry`）。
  pub previous_status: String,
  /// 移す前までの配送回数。
  pub attempts: u32,
}
