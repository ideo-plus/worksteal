//! 壁時計（本番の `ClockPort`）。

use std::time::{SystemTime, UNIX_EPOCH};

use worksteal_domain::TimestampSecs;

use crate::ClockPort;

/// `SystemTime` を読む時計。後退しうるので、核へ渡す前にドライバが下限を取る（核も最大値で抑える）。
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl ClockPort for SystemClock {
  fn now_secs(&self) -> TimestampSecs {
    TimestampSecs::new(self.now_millis() / 1000)
  }

  fn now_millis(&self) -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(0))
  }
}
