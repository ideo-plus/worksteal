//! GitHub Merge Queue からの脱落・エラー理由。

/// Merge Queue 脱落イベントの分類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EjectionReason {
  /// CI チェック失敗による脱落。
  CiFailed,
  /// マージコンフリクトによる脱落。
  MergeConflict,
  /// マージキュー待機または検証のタイムアウト。
  Timeout,
  /// 運用者による手動キュー除外。
  RemovedByUser,
  /// その他の理由による脱落。
  Unknown,
}
