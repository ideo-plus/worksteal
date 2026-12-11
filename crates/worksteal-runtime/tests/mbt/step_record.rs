//! 1 ステップの再生の記録。

use worksteal_runtime::ControlReply;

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
  /// Rust へ送った入力の数（タイマーの空振りの確認は数えない）。0 の一致は「入力なしの一致」。
  pub inputs: usize,
  /// 送った入力への応答。
  pub replies: Vec<ControlReply>,
  /// このステップで Outbox に増えた起動命令の数（割当が起きたか）。
  pub launches: u64,
}
