//! 起動前ゲートが拒否した理由。

/// `claude-start-gate` の拒否理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateDenial {
  /// 前回の起動からの冷却期間中。
  Cooldown,
  /// リポジトリ単位の同時起動上限。
  RepoLimit,
  /// 全体の同時起動上限。
  GlobalLimit,
  /// 起動の最小間隔に満たない。
  MinGap,
  /// 他の起動が予約済み。
  Reserved,
  /// ゲート自体の失敗・タイムアウト・想定外の出力（安全側に拒否として扱う）。
  GateFailed,
}
