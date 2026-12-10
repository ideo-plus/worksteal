//! リポジトリ単位のポイズンピル上限およびバックオフ間隔ポリシー。

use alloc::vec::Vec;

use crate::{AttemptCount, DomainError, DurationSecs, RetryLimit};

/// リポジトリ単位のリトライ・バックオフポリシー。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
  /// `Escalated` へ倒す連続失敗・スティール上限（`1..=10`）。
  limit: RetryLimit,
  /// 非減少の正秒数バックオフ配列（`len >= limit - 1` かつ最小 1 要素）。
  backoff_secs: Vec<DurationSecs>,
}

impl RetryPolicy {
  /// 制約（非空・長さ `>= limit - 1`・各要素 `>= 1`・非減少列）を検証して生成する。
  pub fn new(limit: RetryLimit, backoff_secs: Vec<DurationSecs>) -> Result<Self, DomainError> {
    let min_required = (limit.get() - 1) as usize;
    if backoff_secs.is_empty() || backoff_secs.len() < min_required {
      return Err(DomainError::InvalidRetryPolicy);
    }
    let mut i: usize = 0;
    let mut prev: u64 = 0;
    let mut valid = true;
    while i < backoff_secs.len() {
      let cur = backoff_secs[i].get();
      if cur == 0 || cur < prev {
        valid = false;
      } else {
        prev = cur;
      }
      i += 1;
    }
    if !valid {
      return Err(DomainError::InvalidRetryPolicy);
    }
    Ok(Self { limit, backoff_secs })
  }

  /// `Escalated` へ倒す連続失敗・スティール上限を返す。
  pub const fn limit(&self) -> RetryLimit {
    self.limit
  }

  /// `attempts` 回目失敗（`1 <= attempts < limit`）に適用するバックオフ秒数を返す。
  pub fn backoff_for_attempt(&self, attempts: AttemptCount) -> DurationSecs {
    let raw = attempts.get();
    if raw == 0 || self.backoff_secs.is_empty() {
      return DurationSecs::new(0);
    }
    let idx = (raw - 1) as usize;
    if idx < self.backoff_secs.len() { self.backoff_secs[idx] } else { self.backoff_secs[self.backoff_secs.len() - 1] }
  }
}
