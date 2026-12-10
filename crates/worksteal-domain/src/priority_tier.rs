//! 4 段階の厳格なタスク優先度階層。

/// タスクの優先度階層（数値が小さいほど高優先）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PriorityTier {
  /// ① マージキュー脱落・エラー PR の最優先リカバリ。
  MergeQueueRecovery = 0,
  /// ② 閾値超過の滞留 PR・CI/レビュー回収。
  StalePrRecovery = 1,
  /// ③ バグ修正（`bug-first`）。
  BugFirst = 2,
  /// ④ 通常タスク。
  Normal = 3,
}

impl PriorityTier {
  /// 数値ランク（小さいほど高優先）を返す。
  pub const fn rank(self) -> u8 {
    match self {
      | Self::MergeQueueRecovery => 0,
      | Self::StalePrRecovery => 1,
      | Self::BugFirst => 2,
      | Self::Normal => 3,
    }
  }

  /// 2 つの優先度のうち高い方（ランク値が小さい方）を返す。
  pub const fn higher(self, other: Self) -> Self {
    if self.rank() <= other.rank() { self } else { other }
  }
}
