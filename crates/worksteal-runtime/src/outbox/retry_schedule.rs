//! 配送失敗後の再試行の決め方（純関数）。

use worksteal_domain::TimestampSecs;

use super::OutboxStatus;
use crate::{PortError, PortErrorKind};

/// 指数バックオフと上限回数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetrySchedule;

impl RetrySchedule {
  /// 配送回数の上限。この回数目の失敗で `DeadLetter` にする。
  pub const MAX_ATTEMPTS: u32 = 10;
  /// バックオフの上限（秒）。
  pub const MAX_BACKOFF_SECS: u64 = 300;
  /// `RateLimited` のときの下限（秒）。
  pub const RATE_LIMITED_FLOOR_SECS: u64 = 60;

  /// `attempt` 回目（1 始まり）の失敗の後に待つ秒数：`min(5 * 2^(attempt-1), 300)`、`RateLimited` は 60 秒以上。
  pub fn backoff_secs(attempt: u32, kind: PortErrorKind) -> u64 {
    let exponent = attempt.saturating_sub(1).min(16);
    let base = 5_u64.saturating_mul(1_u64 << exponent).min(Self::MAX_BACKOFF_SECS);
    if kind == PortErrorKind::RateLimited { base.max(Self::RATE_LIMITED_FLOOR_SECS) } else { base }
  }

  /// `attempt` 回目の配送が `error` で失敗した後の状態。
  pub fn after_failure(attempt: u32, error: &PortError, now: TimestampSecs) -> OutboxStatus {
    if !error.is_retryable() || attempt >= Self::MAX_ATTEMPTS {
      return OutboxStatus::DeadLetter;
    }
    let next_at = TimestampSecs::new(now.get().saturating_add(Self::backoff_secs(attempt, error.kind())));
    OutboxStatus::FailedRetry { attempt, next_at }
  }
}

#[cfg(test)]
mod tests {
  use worksteal_domain::TimestampSecs;

  use super::RetrySchedule;
  use crate::{OutboxStatus, PortError, PortErrorKind};

  #[test]
  fn backoff_doubles_from_five_seconds_and_caps_at_three_hundred() {
    let secs: Vec<u64> = (1..=10).map(|a| RetrySchedule::backoff_secs(a, PortErrorKind::Unavailable)).collect();
    assert_eq!(secs, vec![5, 10, 20, 40, 80, 160, 300, 300, 300, 300]);
    assert_eq!(RetrySchedule::backoff_secs(1, PortErrorKind::RateLimited), 60);
    assert_eq!(RetrySchedule::backoff_secs(7, PortErrorKind::RateLimited), 300);
    assert_eq!(RetrySchedule::backoff_secs(u32::MAX, PortErrorKind::Unavailable), 300);
  }

  #[test]
  fn tenth_failure_or_non_retryable_error_is_a_dead_letter() {
    let now = TimestampSecs::new(1_000);
    let unavailable = PortError::new(PortErrorKind::Unavailable, "down");
    assert_eq!(
      RetrySchedule::after_failure(9, &unavailable, now),
      OutboxStatus::FailedRetry { attempt: 9, next_at: TimestampSecs::new(1_300) }
    );
    assert_eq!(RetrySchedule::after_failure(10, &unavailable, now), OutboxStatus::DeadLetter);
    let rejected = PortError::new(PortErrorKind::Rejected, "no");
    assert_eq!(RetrySchedule::after_failure(1, &rejected, now), OutboxStatus::DeadLetter);
  }
}
