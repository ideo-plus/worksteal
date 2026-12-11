//! 同一・後退時刻でも厳密に増加する ULID 生成器。

use worksteal_domain::TaskKey;

use super::{EntropySource, UlidError};

const RANDOM_BITS: u32 = 80;
const RANDOM_MASK: u128 = (1 << RANDOM_BITS) - 1;
const MAX_TIMESTAMP_MS: u64 = (1 << 48) - 1;

/// 上位 48 bit をミリ秒時刻、下位 80 bit を乱数とする ULID を、前回より厳密に大きい値で発行する。
///
/// 時刻が前回以下なら前回の時刻を使い、乱数部に 1 を足す。乱数部が桁あふれしたら `MonotonicOverflow` を返し、
/// 状態は変えない（Fail-First）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonotonicUlidGenerator<E> {
  entropy: E,
  last: Option<u128>,
}

impl<E: EntropySource> MonotonicUlidGenerator<E> {
  /// 発行履歴のない生成器を作る。
  pub const fn new(entropy: E) -> Self {
    Self { entropy, last: None }
  }

  /// 既存の最大 `TaskKey` より後から発行を続ける生成器を作る（再起動をまたいだ単調性）。
  pub fn resume_after(entropy: E, last: TaskKey) -> Self {
    Self { entropy, last: Some(compose(last)) }
  }

  /// 次の `TaskKey` を発行する。
  pub fn next(&mut self, now_ms: u64) -> Result<TaskKey, UlidError> {
    if now_ms > MAX_TIMESTAMP_MS {
      return Err(UlidError::TimestampOutOfRange);
    }
    let value = match self.last {
      | Some(last) if u128::from(now_ms) <= last >> RANDOM_BITS => {
        if last & RANDOM_MASK == RANDOM_MASK {
          return Err(UlidError::MonotonicOverflow);
        }
        last + 1
      },
      | _ => {
        let mut random = [0_u8; 10];
        self.entropy.fill(&mut random)?;
        let bits = random.iter().fold(0_u128, |acc, b| (acc << 8) | u128::from(*b));
        (u128::from(now_ms) << RANDOM_BITS) | bits
      },
    };
    self.last = Some(value);
    Ok(TaskKey::new((value >> 64) as u64, value as u64))
  }
}

fn compose(key: TaskKey) -> u128 {
  (u128::from(key.hi()) << 64) | u128::from(key.lo())
}
