//! 停止の手順の期限（配送中の効果と受信口の停止を待つのは最大 25 秒）。実行中の外部コマンド 1 回（最大 60 秒）は
//! 止めないので、launchd の `ExitTimeOut` は 25＋60＋余裕 5 の 90 秒にする（RR46-003、`worksteal launchd-plist`）。

use std::time::{Duration, Instant};

/// 停止を始めた時刻からの期限。
#[derive(Debug, Clone, Copy)]
pub struct ShutdownPlan {
  deadline: Instant,
}

impl ShutdownPlan {
  /// 待つ上限。
  pub const GRACE: Duration = Duration::from_secs(25);

  /// 今から `GRACE` の期限。
  pub fn start() -> Self {
    Self::within(Self::GRACE)
  }

  /// 今から `grace` の期限（試験用）。
  pub fn within(grace: Duration) -> Self {
    let now = Instant::now();
    Self { deadline: now.checked_add(grace).unwrap_or(now) }
  }

  /// 期限までの残り（過ぎていれば 0）。
  pub fn remaining(&self) -> Duration {
    self.deadline.saturating_duration_since(Instant::now())
  }
}
