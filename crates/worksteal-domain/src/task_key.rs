//! Pure 128-bit integer representation of a ULID task surrogate key.

/// Pure integer representation of a 128-bit ULID task key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskKey {
  hi: u64,
  lo: u64,
}

impl TaskKey {
  /// Constructs a `TaskKey` from its upper and lower 64-bit halves.
  pub const fn new(hi: u64, lo: u64) -> Self {
    Self { hi, lo }
  }

  /// Returns the upper 64 bits.
  pub const fn hi(self) -> u64 {
    self.hi
  }

  /// Returns the lower 64 bits.
  pub const fn lo(self) -> u64 {
    self.lo
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn task_key_orders_lexicographically_by_hi_then_lo() {
    let earlier = TaskKey::new(10, 20);
    let later_lo = TaskKey::new(10, 21);
    let later_hi = TaskKey::new(11, 0);
    assert!(earlier < later_lo);
    assert!(later_lo < later_hi);
    assert_eq!(earlier.hi(), 10);
    assert_eq!(earlier.lo(), 20);
  }
}
