//! ドライバに実行させるポート呼び出し。

use crate::{DispatchId, IdempotencyKey, OutboxPayload, RepoId, TaskSnapshotRequest, TaskUlid, WorktreePath};

/// 核が出す外部呼び出しの要求。結果は入力として核へ戻る。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortRequest {
  /// 最終認可と送信可能性の永続確定を済ませた起動。
  StartPrepared { order: Box<crate::LaunchOrder>, worktree: WorktreePath },
  /// Outbox の 1 行を配送する（`InFlight` を永続化してから出す）。
  Deliver {
    /// 行の冪等キー。
    key: IdempotencyKey,
    /// 配送内容（起動命令が大きいので箱に入れる）。
    payload: Box<OutboxPayload>,
  },
  /// 応答を失った起動の印を照合する。この要求はワーカーを新規に起動しない。
  ReconcileStart {
    /// 元の起動命令のキー。
    key: IdempotencyKey,
    /// ゲート記録に使う対象。
    repo: RepoId,
    /// ゲート表示名解決に使う Orca Repo ID。
    orca_repo_id: String,
    /// 起動要求で実際に使った作業ツリー。
    worktree: WorktreePath,
    /// 起動を確認できた場合にゲート記録を行うか。
    record_start: bool,
  },
  /// 起動済みのゲート対象の起動命令の、起動の記録（`record_start`）だけを出し直す。結果は `key` の配送の結果
  /// （`Completed` か `Failed`）として戻す。
  RecordStart {
    /// 起動命令の行の冪等キー。
    key: IdempotencyKey,
    /// 対象リポジトリ。
    repo: RepoId,
    /// ゲート表示名解決に使う Orca Repo ID。
    orca_repo_id: String,
  },
  /// `stop_unknown` 発生後の終了確認監視（`worker-stop` を再送せず `worker-show` のみ実行する）。
  CheckStopStatus {
    /// 停止命令の行の冪等キー。
    key: IdempotencyKey,
    /// 監視対象の dispatch。
    dispatch: DispatchId,
  },
  /// 起動前ゲートを問う（世代の発行の前）。
  CheckStartGate {
    /// 対象リポジトリ。
    repo: RepoId,
    /// 問い合わせの通し番号（判定の入力にそのまま載せて返す）。
    seq: u64,
  },
  /// D3：前の担当の作業ツリーを検査する。
  InspectWorktree {
    /// この検査要求の通し番号。
    seq: u64,
    /// 対象リポジトリ。
    repo: RepoId,
    /// 対象タスク。
    task: TaskUlid,
    /// 前の担当の作業ツリー。
    worktree: WorktreePath,
  },
  /// 配送単位で確定した再取得。
  Refetch(crate::RefetchOrder),
  /// 1 タスク分を取り直す。
  FetchTaskSnapshot {
    /// 対象タスク（未知の Issue なら `None`）。
    task: Option<TaskUlid>,
    /// 取得の要求。
    request: TaskSnapshotRequest,
  },
  /// 設定ファイルを有界読込する。
  ReadConfig,
}
