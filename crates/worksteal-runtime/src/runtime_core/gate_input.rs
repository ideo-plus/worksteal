//! 外部判定の結果。

use crate::{PortError, RepoId, StartGateVerdict, TaskUlid, WorktreeInspection, WorktreePath};

/// 2 相の外部判定（起動前ゲート・作業ツリー検査）の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateInput {
  /// `claude-start-gate` の判定。許可なら同じ入力の中で 1 本割当を 1 回だけ行う。
  StartGateChecked {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 問い合わせの通し番号（`PortRequest::CheckStartGate` の値。古い問い合わせへの判定は捨てる）。
    seq: u64,
    /// 判定。
    verdict: StartGateVerdict,
  },
  /// D3：前の担当の作業ツリーの検査結果（失敗は引き継ぎ不能として扱う）。
  WorktreeInspected {
    /// 対応する検査要求の通し番号。
    seq: u64,
    /// 実際に検査したツリー。
    worktree: WorktreePath,
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 検査結果。
    result: Result<WorktreeInspection, PortError>,
  },
}
