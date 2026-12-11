//! GraphQL の `rateLimit` から周期を調整する。

use std::collections::BTreeMap;

use worksteal_domain::{DurationSecs, TimestampSecs};

/// `resetAt` ごとに最後に観測した `remaining` を覚え、まだ切り替わっていない全系統で判断する。
///
/// 応答の `rateLimit` は `resetAt` の違う複数の系統が交互に返ることがある。どれか 1 つが尽きれば
/// 次の呼び出しが失敗しうるので、閾値を下回る系統がすべて切り替わるまで待つ。
/// - [`Self::EXTEND_BELOW`] 未満の系統がある：次の定期ポーリングを、それらの `resetAt` の最も遅い時刻まで延ばす。
/// - [`Self::PAUSE_BELOW`] 未満の系統がある：それらの `resetAt` の最も遅い時刻まで、GraphQL の呼び出しをすべて止める。
///
/// `gh` 自体がレート制限で失敗したときは [`Self::cool_down`] で冷却期限を記録し、その間も呼び出しを止める。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RateLimitWindow {
  remaining_by_reset: BTreeMap<TimestampSecs, u64>,
  cooldown_until: Option<TimestampSecs>,
}

impl RateLimitWindow {
  /// これ未満で定期ポーリングの周期を延ばす。
  pub const EXTEND_BELOW: u64 = 500;
  /// これ未満で呼び出しを止める。
  pub const PAUSE_BELOW: u64 = 100;

  /// 空の窓を作る。
  pub fn new() -> Self {
    Self::default()
  }

  /// 応答の `remaining` と `resetAt` を記録する。同じ `resetAt` は最後の値で上書きする。
  pub fn record(&mut self, remaining: u64, reset_at: TimestampSecs) {
    self.remaining_by_reset.insert(reset_at, remaining);
  }

  /// `now` で切り替わっていない系統のうち、`remaining` が `below` 未満のものの最も遅い `resetAt`。
  fn last_reset_below(&self, now: TimestampSecs, below: u64) -> Option<TimestampSecs> {
    self
      .remaining_by_reset
      .range(now..)
      .filter(|(reset_at, remaining)| **reset_at > now && **remaining < below)
      .map(|(reset_at, _)| *reset_at)
      .next_back()
  }

  /// `now` に `gh` がレート制限で失敗したことを記録する。`now + fallback` まで止め、残りが
  /// [`Self::EXTEND_BELOW`] 未満の系統を知っていれば、それらの最も遅い `resetAt` まで延ばす。既存の冷却期限は縮めない。
  pub fn cool_down(&mut self, now: TimestampSecs, fallback: DurationSecs) {
    let known_reset = self.last_reset_below(now, Self::EXTEND_BELOW);
    let until =
      known_reset.into_iter().chain(self.cooldown_until).fold(now.saturating_add(fallback), TimestampSecs::max);
    self.cooldown_until = Some(until);
  }

  fn active_cooldown(&self, now: TimestampSecs) -> Option<TimestampSecs> {
    self.cooldown_until.filter(|until| *until > now)
  }

  /// `now` で切り替わった系統と、過ぎた冷却期限を捨てる。
  pub fn prune(&mut self, now: TimestampSecs) {
    self.remaining_by_reset.retain(|reset_at, _| *reset_at > now);
    self.cooldown_until = self.active_cooldown(now);
  }

  /// `now` で呼び出しを止めているなら、再開してよい時刻を返す。
  pub fn paused_until(&self, now: TimestampSecs) -> Option<TimestampSecs> {
    self.last_reset_below(now, Self::PAUSE_BELOW).max(self.active_cooldown(now))
  }

  /// 期限前の窓の最小の残り（`worksteal_github_rate_limit_remaining`。観測がなければ `None`）。
  pub fn min_remaining(&self, now: TimestampSecs) -> Option<u64> {
    self.remaining_by_reset.range(now..).filter(|(reset_at, _)| **reset_at > now).map(|(_, remaining)| *remaining).min()
  }

  /// 直前のポーリングを `now` に終えたとき、次の定期ポーリングの時刻。
  pub fn next_poll_at(&self, now: TimestampSecs, interval: DurationSecs) -> TimestampSecs {
    let regular = now.saturating_add(interval);
    let extended = self.last_reset_below(now, Self::EXTEND_BELOW).map_or(regular, |reset_at| regular.max(reset_at));
    self.active_cooldown(now).map_or(extended, |until| extended.max(until))
  }
}

#[cfg(test)]
mod tests {
  use worksteal_domain::{DurationSecs, TimestampSecs};

  use super::RateLimitWindow;

  const NOW: TimestampSecs = TimestampSecs::new(1_000);
  const INTERVAL: DurationSecs = DurationSecs::new(60);

  fn at(secs: u64) -> TimestampSecs {
    TimestampSecs::new(secs)
  }

  #[test]
  fn thresholds_are_strict_boundaries() {
    for (remaining, extended, paused) in [(500, false, false), (499, true, false), (100, true, false), (99, true, true)]
    {
      let mut window = RateLimitWindow::new();
      window.record(remaining, at(5_000));
      assert_eq!(window.next_poll_at(NOW, INTERVAL) == at(5_000), extended, "remaining {remaining}");
      assert_eq!(window.paused_until(NOW).is_some(), paused, "remaining {remaining}");
    }
  }

  #[test]
  fn the_minimum_across_two_reset_series_decides() {
    let mut window = RateLimitWindow::new();
    window.record(4_661, at(4_000));
    window.record(80, at(3_000));
    assert_eq!(window.paused_until(NOW), Some(at(3_000)));
    window.record(2_747, at(3_000));
    assert_eq!(window.paused_until(NOW), None);
    assert_eq!(window.next_poll_at(NOW, INTERVAL), at(1_060));
    window.record(450, at(4_000));
    assert_eq!(window.next_poll_at(NOW, INTERVAL), at(4_000));
  }

  #[test]
  fn a_reset_series_stops_counting_once_its_reset_has_passed() {
    let mut window = RateLimitWindow::new();
    window.record(10, at(1_500));
    assert_eq!(window.paused_until(NOW), Some(at(1_500)));
    assert_eq!(window.paused_until(at(1_500)), None);
    window.prune(at(1_500));
    assert_eq!(window, RateLimitWindow::new());
  }

  #[test]
  fn a_cool_down_pauses_until_the_fallback_then_expires() {
    let mut window = RateLimitWindow::new();
    window.cool_down(NOW, INTERVAL);
    assert_eq!(window.paused_until(NOW), Some(at(1_060)));
    assert_eq!(window.paused_until(at(1_059)), Some(at(1_060)));
    assert_eq!(window.paused_until(at(1_060)), None);
    assert_eq!(window.next_poll_at(NOW, DurationSecs::new(10)), at(1_060));
    window.cool_down(at(1_010), DurationSecs::new(5));
    assert_eq!(window.paused_until(at(1_010)), Some(at(1_060)), "a later, shorter cool-down never shortens it");
    window.prune(at(1_060));
    assert_eq!(window, RateLimitWindow::new());
  }

  #[test]
  fn a_cool_down_waits_for_a_known_low_reset() {
    let mut window = RateLimitWindow::new();
    window.record(300, at(4_000));
    window.cool_down(NOW, INTERVAL);
    assert_eq!(window.paused_until(NOW), Some(at(4_000)));
    let mut healthy = RateLimitWindow::new();
    healthy.record(4_000, at(4_000));
    healthy.cool_down(NOW, INTERVAL);
    assert_eq!(healthy.paused_until(NOW), Some(at(1_060)), "a healthy series does not stretch the cool-down");
  }

  #[test]
  fn every_exhausted_series_holds_the_pause_until_its_reset() {
    let mut window = RateLimitWindow::new();
    window.record(10, at(1_100));
    window.record(20, at(2_000));
    assert_eq!(window.paused_until(NOW), Some(at(2_000)));
    assert_eq!(window.paused_until(at(1_100)), Some(at(2_000)));
  }

  #[test]
  fn every_low_series_stretches_the_poll_and_the_cool_down() {
    let mut window = RateLimitWindow::new();
    window.record(300, at(1_100));
    window.record(400, at(2_000));
    assert_eq!(window.next_poll_at(NOW, INTERVAL), at(2_000));
    window.cool_down(NOW, INTERVAL);
    assert_eq!(window.paused_until(NOW), Some(at(2_000)));
  }

  #[test]
  fn extension_never_shortens_the_regular_interval() {
    let mut window = RateLimitWindow::new();
    window.record(10, at(1_010));
    assert_eq!(window.next_poll_at(NOW, INTERVAL), at(1_060));
  }
}
