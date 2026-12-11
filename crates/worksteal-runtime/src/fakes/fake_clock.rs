//! 台本どおりに進む時計。

use worksteal_domain::TimestampSecs;

use crate::ClockPort;

/// テストが動かすまで止まっている時計。実時刻を読まない。
#[derive(Debug)]
pub struct FakeClock {
  millis: u64,
}

impl FakeClock {
  /// `now` 秒ちょうどで止まった時計を作る。
  pub const fn new(now: TimestampSecs) -> Self {
    Self { millis: now.get().saturating_mul(1000) }
  }

  /// 時刻を `now` 秒ちょうどに合わせる（後退も許す）。
  pub const fn set(&mut self, now: TimestampSecs) {
    self.millis = now.get().saturating_mul(1000);
  }

  /// `secs` 秒進める。
  pub const fn advance_secs(&mut self, secs: u64) {
    self.millis = self.millis.saturating_add(secs.saturating_mul(1000));
  }

  /// `millis` ミリ秒進める。
  pub const fn advance_millis(&mut self, millis: u64) {
    self.millis = self.millis.saturating_add(millis);
  }
}

impl ClockPort for FakeClock {
  fn now_secs(&self) -> TimestampSecs {
    TimestampSecs::new(self.millis / 1000)
  }

  fn now_millis(&self) -> u64 {
    self.millis
  }
}
