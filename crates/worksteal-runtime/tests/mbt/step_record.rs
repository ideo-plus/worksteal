//! 1 ステップの再生の記録。

use crate::verdict::Verdict;

/// 再生した 1 ステップ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRecord {
  /// トレース名とステップ番号（0 始まり）。
  pub at: String,
  /// Quint の action 名。
  pub action: &'static str,
  /// Quint の状態を（`ghost` を除いて）変えたか。
  pub changed: bool,
  /// `.fail()` のステップか。
  pub expect_fail: bool,
  /// 判定。
  pub verdict: Verdict,
}
