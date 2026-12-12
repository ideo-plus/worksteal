//! シグナルを受けた時点からの停止計画と、launchd が SIGKILL を送るまでの猶予。

use std::time::{Duration, Instant};

/// 停止を始めた時刻からの期限。
#[derive(Debug, Clone, Copy)]
pub struct ShutdownPlan {
  deadline: Instant,
}

impl ShutdownPlan {
  /// 待つ上限。
  pub const GRACE: Duration = Duration::from_secs(25);

  /// launchd の猶予。停止確認を挟まない最長の書き込み段は Git 防護の 8 呼び出し（各 30 秒）。
  /// Orca の起動 60 秒とゲート記録 30 秒もこの枠内。続けて SQLite 書き込みのロック待ち
  /// 最大 60 秒と、受信口の終了・OS の処理の余裕を見込む。
  pub const LAUNCHD_EXIT_TIMEOUT_SECS: u64 = 8 * 30 + 60 + Self::GRACE.as_secs() + 5;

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
