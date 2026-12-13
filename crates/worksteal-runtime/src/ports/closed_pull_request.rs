//! 未マージで閉じたことが確認された PR の結果。

use worksteal_domain::{PrNumber, TimestampSecs};

/// 未マージで閉じたことが確認された PR（取得結果の欠落と区別する）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClosedPullRequest {
  /// 閉じた PR 番号。
  pub number: PrNumber,
  /// GitHub 上の更新時刻（鮮度照合に使う）。
  pub updated_at: TimestampSecs,
}
