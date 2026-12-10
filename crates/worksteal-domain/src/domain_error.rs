//! 純粋ドメイン層の検証および状態遷移エラー型。

/// ドメインコンストラクタおよび状態遷移関数が返すエラー。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainError {
  /// 正整数（`>= 1`）が必要な識別子または設定値に `0` が指定された。
  ZeroIdentifier,
  /// 単調増加する `FencingEpoch` が `u64::MAX` に到達した。
  EpochOverflow,
  /// 値が許容範囲外である。
  OutOfRange,
  /// 同一の `TaskKey` が既にリポジトリプールに存在する。
  DuplicateTaskKey,
  /// 同一の `WorkerKey` が既にリポジトリプールに存在する。
  DuplicateWorkerKey,
  /// 同一の `RepoKey` が既にスケジューラに存在する。
  DuplicateRepoKey,
  /// 指定された `IssueNumber` が既に別のアクティブタスクへ帰属している。
  IssueAlreadyOwned,
  /// 指定された `PrNumber` が既に別のアクティブタスクへ紐付いている。
  PrAlreadyLinked,
  /// 対象のタスクが存在しない。
  TaskNotFound,
  /// 対象のワーカースロットが存在しない。
  WorkerNotFound,
  /// 対象のリポジトリプールが存在しない。
  RepoNotFound,
  /// 現在のタスク状態では要求された遷移を実行できない。
  InvalidStateTransition,
  /// フェンシングトークン（`FencingEpoch`）が一致しない、または有効リースが存在しない。
  StaleEpoch,
  /// ワーカー枠上限 `max_workers` に到達しておりスロットを追加できない。
  WorkerCapacityExceeded,
  /// 設定再読込で現行 `Busy` ワーカー数を下回る `max_workers` 縮小が要求された。
  MaxWorkersShrinkBelowBusy,
  /// リトライポリシーのバックオフ配列が不正（長さ不足・ゼロ秒・非単調）である。
  InvalidRetryPolicy,
  /// `Busy`（または稼働中 `Draining`）ワーカーが残存するリポジトリプールの削除が要求された。
  RepoHasBusyWorkers,
  /// 取り込むリポジトリプールが整合条件 `WellFormed` を満たさない。
  PoolNotWellFormed,
}
